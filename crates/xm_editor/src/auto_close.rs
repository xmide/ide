//! Brackets and quotes in pairs: an opening one that is typed brings its closing one, which
//! is typed over when the user types it too; it goes around what is selected; and backspace
//! between the two takes both. Not in a text field, nor with [`EditorOptions::auto_close`]
//! off. A language can have some that are not closed: see [`Document::set_not_closed`].
//!
//! [`EditorOptions::auto_close`]: crate::EditorOptions::auto_close
//! [`Document::set_not_closed`]: crate::Document::set_not_closed

use std::cell::Cell;
use std::ops::Range;

use gpui::Context;
use xm_text::{Selection, Selections};

use crate::completion::in_word;
use crate::editor::Editor;
use crate::indent::BRACKETS;

const QUOTES: [char; 3] = ['"', '\'', '`'];

/// The closing brackets and quotes the editor wrote, while the cursor stays before them. Only
/// these are typed over: another one is there because the user wanted it.
#[derive(Default)]
pub(crate) struct AutoClosed {
    /// The version of the text these are for. In any other they are of no use: something
    /// other than typing changed it.
    version: u64,
    /// From after the opening one to before the closing one.
    pairs: Vec<Range<usize>>,
}

impl AutoClosed {
    /// Whether there is one at `offset` of the text in `version`.
    fn is_at(&self, offset: usize, version: u64) -> bool {
        self.version == version && self.pairs.iter().any(|pair| pair.end == offset)
    }

    /// Forgets the pairs no cursor is inside.
    pub(crate) fn keep_around(&mut self, selections: &Selections) {
        let inside = |pair: &Range<usize>| {
            let mut heads = selections.iter().map(|it| it.head());
            heads.any(|head| pair.start <= head && head <= pair.end)
        };
        self.pairs.retain(inside);
    }

    /// The text of version `from` became that of version `to` with `edits`, which are in
    /// order and in offsets of the old one.
    pub(crate) fn follow(&mut self, edits: &[(Range<usize>, &str)], from: u64, to: u64) {
        if self.version != from {
            self.pairs.clear();
        }
        self.version = to;
        // From the last: each leaves the ones before it where they were.
        for (range, text) in edits.iter().rev() {
            self.pairs.retain_mut(|pair| {
                // What is written right before the closing one is inside the pair.
                let moved = |offset| offset - range.len() + text.len();
                if range.start > pair.end {
                    return true;
                }
                if range.end <= pair.start && range.start < pair.start {
                    *pair = moved(pair.start)..moved(pair.end);
                    return true;
                }
                // Something of the pair itself is replaced, or else what is inside it.
                let inside = pair.start <= range.start && range.end <= pair.end;
                if inside {
                    pair.end = moved(pair.end);
                }
                inside
            });
        }
    }
}

/// Whether a quote is open at the end of `text`, the start of a line.
fn is_open(text: &str, quote: char) -> bool {
    let (mut open, mut escaped) = (false, false);
    for c in text.chars() {
        open ^= c == quote && !escaped;
        escaped = c == '\\' && !escaped;
    }
    open
}

/// Whether what comes after `text` is escaped.
fn is_escaped(text: &str) -> bool {
    (text.len() - text.trim_end_matches('\\').len()) % 2 == 1
}

impl Editor {
    /// The text before and after `offset` in its line.
    fn around(&self, offset: usize) -> (String, String) {
        let point = self.buffer.offset_to_point(offset).unwrap_or_default();
        let mut line = self.buffer.line_text(point.line).unwrap_or_default();
        let after = line.split_off(point.column.min(line.len()));
        (line, after)
    }

    /// Types `text` in `range`, which is what is being composed or else that of the primary
    /// selection, if it is a bracket or a quote with more to do than writing it. Returns
    /// `false`, with nothing typed, if it is not.
    pub(crate) fn type_pair(
        &mut self,
        range: &Range<usize>,
        text: &str,
        cx: &mut Context<Self>,
    ) -> bool {
        let mut chars = text.chars();
        let (Some(typed), None) = (chars.next(), chars.next()) else {
            return false;
        };
        if self.read_only || self.single_line || !self.options.auto_close {
            return false;
        }
        // On many keyboards a quote is a dead key, and is composed.
        let composed = self.marked.is_some();
        let ranges: Vec<_> = match composed {
            true if self.selections.len() > 1 => return false,
            true => vec![range.clone()],
            false if *range != self.selection().range() => return false,
            false => self.selections.iter().map(|it| it.range()).collect(),
        };
        if self.type_over(typed, &ranges, composed, cx) {
            return true;
        }
        let bracket = BRACKETS.iter().find(|(open, _)| *open == typed);
        let quote = QUOTES.contains(&typed).then_some((typed, typed));
        let Some((_, close)) = bracket.copied().or(quote) else {
            return false;
        };
        if !composed && ranges.iter().all(|range| !range.is_empty()) {
            self.surround(text, &close.to_string(), cx);
            return true;
        }
        self.document().read(cx).is_closed(typed) && self.open_pair(text, close, ranges, cx)
    }

    /// Goes past the closing `typed` that is next at every cursor, if the editor wrote it.
    fn type_over(
        &mut self,
        typed: char,
        ranges: &[Range<usize>],
        composed: bool,
        cx: &mut Context<Self>,
    ) -> bool {
        let is_over = |range: &Range<usize>| {
            (composed || range.is_empty())
                && self.auto_closed.is_at(range.end, self.document_version)
                && self.around(range.end).1.starts_with(typed)
                && !(QUOTES.contains(&typed) && is_escaped(&self.around(range.start).0))
        };
        if !ranges.iter().all(is_over) {
            return false;
        }
        let len = typed.len_utf8();
        if composed {
            // What was composed is in the text: it goes, and the one after it stays.
            let text = typed.to_string();
            let edits = ranges.iter().map(|it| (it.start..it.end + len, &*text));
            self.replace_each(edits.collect(), cx);
        } else {
            self.step_over_suggested(typed, cx);
            let past = |it: Selection| Selection::new(it.head() + len, it.head() + len);
            self.set_selections(self.selections.map(past), cx);
        }
        true
    }

    /// Puts `open` and `close` around each selection, which stays selected.
    fn surround(&mut self, open: &str, close: &str, cx: &mut Context<Self>) {
        let mut edits = Vec::with_capacity(self.selections.len() * 2);
        for range in self.selections.iter().map(|it| it.range()) {
            edits.push((range.start..range.start, open));
            edits.push((range.end..range.end, close));
        }
        let written = Cell::new(0);
        let after = self.selections.map(|it| {
            let by = written.get() + open.len();
            written.set(by + close.len());
            Selection::new(it.anchor() + by, it.head() + by)
        });
        self.replace_each(edits, cx);
        self.select_typed(after, cx);
        self.close_undo_group(cx);
    }

    /// Writes `open` at every range, with `close` after the cursor where it is wanted. Returns
    /// `false`, with nothing written, if it is nowhere.
    fn open_pair(
        &mut self,
        open: &str,
        close: char,
        ranges: Vec<Range<usize>>,
        cx: &mut Context<Self>,
    ) -> bool {
        let closes = ranges.iter().map(|range| self.wants_closing(range, close));
        let closes: Vec<bool> = closes.collect();
        if !closes.contains(&true) {
            return false;
        }
        let pair = format!("{open}{close}");
        let edits = ranges.into_iter().zip(&closes);
        let edits = edits.map(|(range, closes)| (range, if *closes { &*pair } else { open }));
        self.replace_each(edits.collect(), cx);

        let mut inside = Vec::with_capacity(closes.len());
        for (cursor, closes) in self.selections.iter().zip(closes) {
            let at = cursor.head() - if closes { close.len_utf8() } else { 0 };
            inside.push(at);
            if closes {
                self.auto_closed.pairs.push(at..at);
            }
        }
        if let Some(inside) = Selections::cursors(inside, self.selections.primary_index()) {
            self.select_typed(inside, cx);
        }
        self.completions_after_typing(open, cx);
        self.signature_after_typing(open, cx);
        true
    }

    /// Whether the bracket or quote closed by `close` brings it when written in `range`: not
    /// before a word or what else it could be meant to go around.
    fn wants_closing(&self, range: &Range<usize>, close: char) -> bool {
        let next = self.around(range.end).1.chars().next();
        let ends = |c: char| c.is_whitespace() || ")]}>,;:.".contains(c);
        if !next.is_none_or(ends) && !self.auto_closed.is_at(range.end, self.document_version) {
            return false;
        }
        if !QUOTES.contains(&close) {
            return true;
        }
        let before = self.around(range.start).0;
        // An apostrophe, the third of three quotes, or the one that closes a string. After
        // `&` and `<`, a lone one is more often a name (`&'a`) than a text.
        let not_after = |c: char| in_word(c) || c == close || (close == '\'' && "&<".contains(c));
        !before.ends_with(not_after) && !is_escaped(&before) && !is_open(&before, close)
    }

    /// Selects `after` what was just written, also when it is written again by redo.
    fn select_typed(&mut self, after: Selections, cx: &mut Context<Self>) {
        self.update_document(cx, |document, _| document.select_after(after.clone()));
        self.selections = after;
        self.show_cursor(cx);
    }

    /// The bracket or quote before `offset` and the one after it, if they are a pair.
    pub(crate) fn empty_pair(&self, offset: usize) -> Option<Range<usize>> {
        if self.single_line || !self.options.auto_close {
            return None;
        }
        let (mut before, after) = self.around(offset);
        let (open, close) = (before.pop()?, after.chars().next()?);
        // Between two texts (`"a""b"`) the first quote is the end of one.
        let quotes = open == close
            && QUOTES.contains(&open)
            && !is_escaped(&before)
            && !is_open(&before, open);
        let is_pair = quotes || BRACKETS.contains(&(open, close));
        is_pair.then(|| offset - open.len_utf8()..offset + close.len_utf8())
    }
}

#[cfg(test)]
mod tests {
    use gpui::{AppContext, Entity, EntityInputHandler, TestAppContext, VisualTestContext};
    use xm_text::Buffer;

    use super::*;
    use crate::editor::tests::{click_in_the_editor, open_editor};
    use crate::indent::tests::{select, state};

    /// What typing `keys` makes of `text`, with cursors at each `|`.
    fn typed(
        text: &str,
        keys: &str,
        editor: &Entity<Editor>,
        cx: &mut VisualTestContext,
    ) -> String {
        let cursors = text.match_indices('|').enumerate();
        let cursors: Vec<_> = cursors.map(|(i, (at, _))| (at - i, at - i)).collect();
        let document = editor.read_with(cx, |editor, _| editor.document().clone());
        document.update(cx, |document, cx| {
            document.reload(&text.replace('|', ""), cx)
        });
        select(editor, &cursors, cx);
        cx.simulate_input(keys);
        state(editor, cx)
    }

    #[gpui::test]
    fn a_closing_one_comes_with_its_opening_one_and_is_typed_over(cx: &mut TestAppContext) {
        let (editor, cx) = open_editor("", cx);
        click_in_the_editor(cx);
        let mut check = |text, keys, after| {
            assert_eq!(typed(text, keys, &editor, cx), after, "{keys} in {text}");
        };
        check("a|", "(", "a(|)");
        check("a|", "([{", "a([{|}])");
        check("a|", "(b[c]);", "a(b[c]);|");
        check("|", "f(\"x\", 'y', `z`)", "f(\"x\", 'y', `z`)|");
        // At every cursor.
        check("a|\nb|", "(ñ)", "a(ñ)|\nb(ñ)|");
        check("a|, b|", "(x)", "a(x)|, b(x)|");
        // One that was there is not typed over, and the one that came is only once.
        check("(a|)", ")", "(a)|)");
        check("|", "())", "())|");
        // Not before what it could go around, unless it is one that came too.
        check("|a", "(", "(|a");
        check("|\"a\"", "(", "(|\"a\"");
        check("|", "\"{", "\"{|}\"");
        check("|) + b", "(", "(|)) + b");
        // Only where it is wanted.
        check("| |a", "(", "(|) (|a");
    }

    #[gpui::test]
    fn a_quote_that_closes_or_is_no_quote_comes_alone(cx: &mut TestAppContext) {
        let (editor, cx) = open_editor("", cx);
        click_in_the_editor(cx);
        let mut check = |text, keys, after| {
            assert_eq!(typed(text, keys, &editor, cx), after, "{keys} in {text}");
        };
        check("don|", "'t", "don't|");
        check("\"a |", "\"", "\"a \"|");
        check("\"a\", |", "\"", "\"a\", \"|\"");
        check("|", "\"\"\"", "\"\"\"|");
        check("x: |", "&'a T", "x: &'a T|");
        // An escaped one is of the text.
        check("|", "\"\\\"", "\"\\\"|\"");
        check("|", "\"\\\\\"", "\"\\\\\"|");
    }

    #[gpui::test]
    fn one_the_language_does_not_close_only_goes_around_what_is_selected(cx: &mut TestAppContext) {
        let (editor, cx) = open_editor("", cx);
        click_in_the_editor(cx);
        let document = editor.read_with(cx, |editor, _| editor.document().clone());
        assert_eq!(typed("a: |", "'", &editor, cx), "a: '|'");
        document.update(cx, |document, _| document.set_not_closed(vec!['\'', '{']));
        assert_eq!(typed("a: |", "'b", &editor, cx), "a: 'b|");
        assert_eq!(typed("a |", "{(\"", &editor, cx), "a {(\"|\")");
        typed("ab|", "", &editor, cx);
        select(&editor, &[(0, 2)], cx);
        cx.simulate_input("'");
        assert_eq!(state(&editor, cx), "'[ab>'");
    }

    #[gpui::test]
    fn typing_one_with_a_selection_goes_around_it(cx: &mut TestAppContext) {
        let (editor, cx) = open_editor("ab cd\nef", cx);
        click_in_the_editor(cx);
        let after = |keys, cx: &mut VisualTestContext| {
            cx.simulate_keystrokes(keys);
            state(&editor, cx)
        };
        select(&editor, &[(0, 2), (8, 4)], cx);
        assert_eq!(state(&editor, cx), "[ab> c>d\nef[");
        cx.simulate_input("(");
        assert_eq!(state(&editor, cx), "([ab>) c(>d\nef[)");
        cx.simulate_input("\"");
        let twice = "(\"[ab>\") c(\">d\nef[\")";
        assert_eq!(state(&editor, cx), twice);
        assert_eq!(after("cmd-z", cx), "([ab>) c(>d\nef[)");
        assert_eq!(after("cmd-shift-z", cx), twice);
        assert_eq!(after("cmd-z cmd-z", cx), "[ab> c>d\nef[");
        // A closing one is a text like any other.
        cx.simulate_input(")");
        assert_eq!(state(&editor, cx), ")| c)|");
    }

    #[gpui::test]
    fn backspace_takes_both_of_an_empty_pair(cx: &mut TestAppContext) {
        let (editor, cx) = open_editor("", cx);
        click_in_the_editor(cx);
        let mut check = |text, after| {
            typed(text, "", &editor, cx);
            cx.simulate_keystrokes("backspace");
            assert_eq!(state(&editor, cx), after, "in {text}");
        };
        check("a(|)", "a|");
        check("a(\"|\")", "a(|)");
        check("(|) [|] (|]", "| | |]");
        check("(a|)", "(|)");
        check("(| )", "| )");
        check("\"a\"|\"b\"", "\"a|\"b\"");
        // Delete takes only what is after.
        typed("(|)", "", &editor, cx);
        cx.simulate_keystrokes("delete");
        assert_eq!(state(&editor, cx), "(|");
    }

    #[gpui::test]
    fn only_one_that_is_still_around_the_cursor_is_typed_over(cx: &mut TestAppContext) {
        let (editor, cx) = open_editor("", cx);
        click_in_the_editor(cx);
        let after = |keys, cx: &mut VisualTestContext| {
            cx.simulate_keystrokes(keys);
            state(&editor, cx)
        };
        // Moving and deleting inside it, it is.
        typed("|", "(ab", &editor, cx);
        assert_eq!(after("left backspace right", cx), "(b|)");
        cx.simulate_input(")");
        assert_eq!(state(&editor, cx), "(b)|");
        // Not once the cursor left it, or its opening one is gone.
        typed("|", "(b", &editor, cx);
        assert_eq!(after("right left", cx), "(b|)");
        cx.simulate_input(")");
        assert_eq!(state(&editor, cx), "(b)|)");
        typed("|", "(b", &editor, cx);
        assert_eq!(after("shift-home backspace", cx), "|)");
        cx.simulate_input(")");
        assert_eq!(state(&editor, cx), ")|)");

        // A pair is undone and redone with the cursor in it.
        typed("|", "(", &editor, cx);
        assert_eq!(after("cmd-z", cx), "|");
        assert_eq!(after("cmd-shift-z", cx), "(|)");
    }

    #[gpui::test]
    fn a_quote_that_is_composed_comes_with_its_pair(cx: &mut TestAppContext) {
        let (editor, cx) = open_editor("", cx);
        let compose = |cx: &mut VisualTestContext| {
            editor.update_in(cx, |editor, window, cx| {
                editor.replace_and_mark_text_in_range(None, "`", Some(1..1), window, cx);
                editor.replace_text_in_range(None, "`", window, cx);
            });
            state(&editor, cx)
        };
        assert_eq!(compose(cx), "`|`");
        assert_eq!(compose(cx), "``|");
    }

    #[gpui::test]
    fn nothing_of_it_when_turned_off_or_in_a_text_field(cx: &mut TestAppContext) {
        let (editor, cx) = open_editor("", cx);
        click_in_the_editor(cx);
        editor.update(cx, |editor, _| editor.options.auto_close = false);
        assert_eq!(typed("|", "(\"", &editor, cx), "(\"|");
        typed("(|)", "", &editor, cx);
        cx.simulate_keystrokes("backspace");
        assert_eq!(state(&editor, cx), "|)");
        select(&editor, &[(0, 1)], cx);
        cx.simulate_input("(");
        assert_eq!(state(&editor, cx), "(|");

        let field = cx.update(|window, cx| cx.new(|cx| Editor::single_line(window, cx)));
        field.update_in(cx, |field, window, cx| {
            field.replace_text_in_range(None, "(", window, cx);
            assert_eq!(field.buffer.text(), Buffer::from("(").text());
        });
    }
}
