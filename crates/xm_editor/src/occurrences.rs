//! Selecting the other places where the text has what is selected, one more each time or all
//! at once, to change them together.
//!
//! From a cursor, it is the word it is at, and only whole words are looked for. From
//! something the user selected, it is that text anywhere. Case always counts.

use std::ops::Range;

use gpui::Context;
use xm_text::{Buffer, Selection, Selections};

use crate::completion::in_word;
use crate::editor::Editor;
use crate::find::{FindOptions, expression, matches};

/// The word a cursor at `offset` touches, the one after it first.
fn word_at(offset: usize, buffer: &Buffer) -> Option<Selection> {
    let after = buffer.chars_after(offset).next();
    let before = buffer.chars_before(offset).next();
    let inside = match (before, after) {
        (_, Some(after)) if in_word(after) => offset,
        (Some(before), _) if in_word(before) => offset - before.len_utf8(),
        _ => return None,
    };
    let word = Selection::word_at(inside, buffer);
    Some(word).filter(|word| !word.is_empty())
}

impl Editor {
    /// Selects the word at every cursor. Returns whether there was any.
    fn select_words(&mut self, cx: &mut Context<Self>) -> bool {
        let word = |it: Selection| match it.is_empty() {
            true => word_at(it.head(), &self.buffer).unwrap_or(it),
            false => it,
        };
        let words = self.selections.map(word);
        if words.primary().is_empty() {
            return false;
        }
        self.select_occurrences(words, true, cx);
        true
    }

    /// Selects these, which are whole words if it started from a cursor: it goes on looking
    /// for words while nothing else is selected.
    fn select_occurrences(&mut self, all: Selections, words: bool, cx: &mut Context<Self>) {
        self.jump_to(all, cx);
        self.selected_words = words.then(|| self.selections.clone());
    }

    /// Where the text has what the primary selection has, and whether as whole words.
    fn occurrences(&self) -> (Vec<Range<usize>>, bool) {
        let words = self.selected_words.as_ref() == Some(&self.selections);
        let options = FindOptions {
            match_case: true,
            whole_word: words,
            regex: false,
        };
        let text = self.buffer.text_in_range(self.selection().range());
        let found = match expression(&text, options) {
            Ok(Some(regex)) => matches(&regex, words, &self.buffer),
            // Nothing selected, or far too much to look for.
            _ => Vec::new(),
        };
        (found, words)
    }

    /// With only a cursor, selects the word at it. With something selected, selects also the
    /// next place that has the same, going on from the start of the text after its end.
    pub(crate) fn select_next_occurrence(&mut self, cx: &mut Context<Self>) {
        if self.selection().is_empty() {
            self.select_words(cx);
            return;
        }
        let (found, words) = self.occurrences();
        let taken: Vec<_> = self.selections.iter().map(|it| it.range()).collect();
        let is_free = |range: &&Range<usize>| {
            let next = taken.partition_point(|it| it.end <= range.start);
            taken.get(next).is_none_or(|it| it.start >= range.end)
        };
        let (before, after) =
            found.split_at(found.partition_point(|it| it.start < self.selection().range().end));
        if let Some(next) = after.iter().chain(before).find(is_free) {
            let mut all = self.selections.clone();
            all.add(Selection::new(next.start, next.end));
            self.select_occurrences(all, words, cx);
        }
    }

    /// Selects every place that has what is selected or, with only a cursor, the word at it.
    /// The view stays where it is.
    pub(crate) fn select_all_occurrences(&mut self, cx: &mut Context<Self>) {
        if self.selection().is_empty() && !self.select_words(cx) {
            return;
        }
        let (found, words) = self.occurrences();
        let selected = self.selection().range();
        // All have the same text, so the same length.
        let len = selected.len();
        let primary = found.partition_point(|it| it.end <= selected.start);
        let starts = found.iter().map(|it| it.start);
        if let Some(starts) = Selections::cursors(starts, primary) {
            let all = starts.map(|it| Selection::new(it.head(), it.head() + len));
            self.select_occurrences(all, words, cx);
        }
    }
}

#[cfg(test)]
mod tests {
    use gpui::{Entity, TestAppContext, VisualTestContext};

    use super::*;
    use crate::editor::tests::{click_in_the_editor, open_editor};
    use crate::indent::tests::{select, state};

    fn after(keys: &str, editor: &Entity<Editor>, cx: &mut VisualTestContext) -> String {
        cx.simulate_keystrokes(keys);
        state(editor, cx)
    }

    #[gpui::test]
    fn a_key_selects_the_word_and_then_the_next_ones(cx: &mut TestAppContext) {
        let (editor, cx) = open_editor("ab abc\nab(ab) Ab\n", cx);
        click_in_the_editor(cx);
        // From inside the word, and only that word.
        select(&editor, &[(8, 8)], cx);
        assert_eq!(after("cmd-d", &editor, cx), "ab abc\n[ab>(ab) Ab\n");
        assert_eq!(after("cmd-d", &editor, cx), "ab abc\n[ab>([ab>) Ab\n");
        // After the last, from the start. Then there are no more.
        let all = "[ab> abc\n[ab>([ab>) Ab\n";
        assert_eq!(after("cmd-d", &editor, cx), all);
        assert_eq!(after("cmd-d", &editor, cx), all);
        cx.simulate_input("x");
        assert_eq!(state(&editor, cx), "x| abc\nx|(x|) Ab\n");
        // Escape leaves the last one selected.
        cx.simulate_keystrokes("cmd-z");
        assert_eq!(after("escape", &editor, cx), "[ab> abc\nab(ab) Ab\n");

        // The word before the cursor, if none is after; at none, nothing.
        select(&editor, &[(9, 9)], cx);
        assert_eq!(after("cmd-d", &editor, cx), "ab abc\n[ab>(ab) Ab\n");
        select(&editor, &[(13, 13)], cx);
        assert_eq!(after("cmd-d", &editor, cx), "ab abc\nab(ab)| Ab\n");
        // At every cursor.
        select(&editor, &[(0, 0), (4, 4)], cx);
        assert_eq!(after("cmd-d", &editor, cx), "[ab> [abc>\nab(ab) Ab\n");
    }

    #[gpui::test]
    fn what_the_user_selected_is_looked_for_anywhere(cx: &mut TestAppContext) {
        let (editor, cx) = open_editor("ab abc a.c\nab", cx);
        click_in_the_editor(cx);
        select(&editor, &[(2, 0)], cx);
        assert_eq!(after("cmd-d", &editor, cx), ">ab[ [ab>c a.c\nab");
        // As it is written, not as an expression, and with line breaks.
        select(&editor, &[(7, 10)], cx);
        assert_eq!(after("cmd-d", &editor, cx), "ab abc [a.c>\nab");
        let (editor, cx) = open_editor("a\nb a\nb", cx);
        select(&editor, &[(0, 3)], cx);
        editor.update(cx, |editor, cx| editor.select_next_occurrence(cx));
        assert_eq!(state(&editor, cx), "[a\nb> [a\nb>");
        // Nothing twice: these would overlap what is selected.
        let (editor, cx) = open_editor("aaaaa", cx);
        select(&editor, &[(1, 3)], cx);
        editor.update(cx, |editor, cx| editor.select_next_occurrence(cx));
        assert_eq!(state(&editor, cx), "a[aa>aa");
    }

    #[gpui::test]
    fn all_are_selected_at_once_without_moving_the_view(cx: &mut TestAppContext) {
        let (editor, cx) = open_editor("ab abc\nab(ab) Ab\n", cx);
        click_in_the_editor(cx);
        select(&editor, &[(10, 10)], cx);
        let all = "[ab> abc\n[ab>([ab>) Ab\n";
        assert_eq!(after("cmd-shift-l", &editor, cx), all);
        // The one it was asked from is the one that is left.
        assert_eq!(after("escape", &editor, cx), "ab abc\nab([ab>) Ab\n");
        select(&editor, &[(0, 2)], cx);
        let anywhere = "[ab> [ab>c\n[ab>([ab>) Ab\n";
        assert_eq!(after("cmd-shift-l", &editor, cx), anywhere);
        // At no word.
        select(&editor, &[(13, 13)], cx);
        assert_eq!(after("cmd-shift-l", &editor, cx), "ab abc\nab(ab)| Ab\n");

        let (editor, cx) = open_editor(&"word\n".repeat(400), cx);
        let scroll = editor.update(cx, |editor, cx| {
            editor.jump_to(Selection::cursor(1000), cx);
            editor.select_all_occurrences(cx);
            editor.selections.len()
        });
        assert_eq!(scroll, 400);
        cx.run_until_parked();
        let primary = editor.read_with(cx, |editor, _| {
            assert!(editor.visible_lines().contains(&200));
            editor.selection().range()
        });
        assert_eq!(primary, 1000..1004);
    }
}
