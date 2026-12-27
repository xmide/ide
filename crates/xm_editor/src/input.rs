//! How typed text reaches the editor.
//!
//! Plain typing is not a matter of key presses: one character can take several keys (`´`
//! then `e` gives `é`; an input method turns typed syllables into a Chinese character) and
//! text can arrive with no key at all (the emoji picker, dictation). The operating system
//! works that out and talks to the focused text field through a small protocol, which GPUI
//! exposes as [`EntityInputHandler`]. The editor answers questions about its text and applies
//! the replacements it is told to.
//!
//! Two things to know when reading this file:
//!
//! - The system counts positions in UTF-16 code units, the buffer in UTF-8 bytes. Everything
//!   is converted on the way in and out.
//! - Text being composed is *marked*: it is already in the buffer, underlined, and the next
//!   message replaces it, with the final character or with a longer composition.

use std::ops::Range;
use std::time::{Duration, Instant};

use gpui::{
    App, Bounds, Context, EntityInputHandler, Global, Pixels, Point, UTF16Selection, Window, point,
    px, size,
};
use xm_text::Selection;

use crate::Editor;

/// When the user wrote something last, in an editor or elsewhere, unless they were done with it.
/// An editor says so of what it is given, as the keys of a text that is being composed are not
/// heard by anybody else.
#[derive(Default)]
pub struct LastWritten(Option<Instant>);

impl Global for LastWritten {}

impl LastWritten {
    /// The user writes.
    pub fn now(cx: &mut App) {
        let now = cx.background_executor().now();
        cx.set_global(Self(Some(now)));
    }

    /// The user did something else than to write on.
    pub fn is_over(cx: &mut App) {
        cx.set_global(Self(None));
    }

    pub fn is_within(time: Duration, cx: &App) -> bool {
        let now = cx.background_executor().now();
        let last = cx.try_global::<Self>().and_then(|it| it.0);
        last.is_some_and(|it| now.duration_since(it) < time)
    }
}

impl Editor {
    fn range_to_utf16(&self, range: &Range<usize>) -> Range<usize> {
        self.buffer.offset_to_utf16(range.start)..self.buffer.offset_to_utf16(range.end)
    }

    fn range_from_utf16(&self, range: &Range<usize>) -> Range<usize> {
        self.buffer.utf16_to_offset(range.start)..self.buffer.utf16_to_offset(range.end)
    }

    /// What a replacement applies to: the range the system gave, else the text being
    /// composed, else the cursor.
    fn replacement_range(&self, range_utf16: Option<Range<usize>>) -> Range<usize> {
        range_utf16
            .map(|range| self.range_from_utf16(&range))
            .or_else(|| self.marked.clone())
            .unwrap_or_else(|| self.selection().range())
    }
}

/// The byte offset in `text` of a position given in UTF-16 code units.
fn utf16_to_byte(text: &str, utf16_offset: usize) -> usize {
    let mut units = 0;
    for (offset, c) in text.char_indices() {
        if units >= utf16_offset {
            return offset;
        }
        units += c.len_utf16();
    }
    text.len()
}

impl EntityInputHandler for Editor {
    fn text_for_range(
        &mut self,
        range_utf16: Range<usize>,
        adjusted_range: &mut Option<Range<usize>>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<String> {
        let range = self.range_from_utf16(&range_utf16);
        // The range asked for may have been cut to fit; say which text is really returned.
        *adjusted_range = Some(self.range_to_utf16(&range));
        Some(self.buffer.text_in_range(range))
    }

    fn selected_text_range(
        &mut self,
        _ignore_disabled_input: bool,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        Some(UTF16Selection {
            range: self.range_to_utf16(&self.selection().range()),
            reversed: self.selection().head() < self.selection().anchor(),
        })
    }

    fn marked_text_range(
        &self,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Range<usize>> {
        self.marked.as_ref().map(|range| self.range_to_utf16(range))
    }

    /// The composition is over and what was composed stays as it is.
    fn unmark_text(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        self.marked = None;
        cx.notify();
    }

    /// Final text: ordinary typing, or the result of a composition.
    fn replace_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        text: &str,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // A key nobody handled can come back as the character it types. A text field leaves
        // enter and tab to its owner; if the owner does not want them either, they are not
        // text for it.
        if self.single_line && !text.is_empty() && text.chars().all(char::is_control) {
            return;
        }
        LastWritten::now(cx);
        let range = self.replacement_range(range_utf16);
        if self.is_suggested(&range, text) {
            return self.replace(range, text, cx);
        }
        if self.type_pair(&range, text, cx) {
            return;
        }
        // Typed where the cursors are, not in place of a composition.
        if range == self.selection().range() && self.type_closing_bracket(text, cx) {
            return;
        }
        self.replace(range, text, cx);
    }

    /// Text still being composed: it goes in the buffer and is remembered as marked, so the
    /// next message replaces it. `new_selected_range_utf16` is where the system wants the
    /// cursor, counted from the start of `new_text`.
    fn replace_and_mark_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        new_selected_range_utf16: Option<Range<usize>>,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // Nothing is composed where nothing is written.
        if self.read_only {
            return;
        }
        LastWritten::now(cx);
        let range = self.replacement_range(range_utf16);
        let suggested = self.suspend_suggestion(&range);
        self.replace(range, new_text, cx);
        // Every cursor is now right after its copy of the text. The one remembered as
        // marked is the primary's; the next replacement finds the others from it.
        let start = |selection: Selection| selection.head().saturating_sub(new_text.len());
        if !new_text.is_empty() {
            let start = start(self.selection());
            self.marked = Some(start..start + new_text.len());
        }
        if let Some(selected) = new_selected_range_utf16 {
            let from = utf16_to_byte(new_text, selected.start);
            let to = utf16_to_byte(new_text, selected.end);
            self.selections = self.selections.map(|selection| {
                let start = start(selection);
                Selection::new(start + from, start + to)
            });
        }
        if let Some(suggested) = suggested {
            self.resume_suggestion(suggested, new_text.len(), cx);
        }
    }

    /// Where a piece of text is on screen, so the system can put its own windows next to it
    /// (the list of candidates of an input method, the emoji picker).
    fn bounds_for_range(
        &mut self,
        range_utf16: Range<usize>,
        element_bounds: Bounds<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let offset = self.buffer.utf16_to_offset(range_utf16.start);
        let position = self.buffer.offset_to_point(offset).ok()?;
        let line = self.buffer.line_text(position.line).ok()?;
        let measure = self.measure_line(position.line, &line, self.char_width, window, cx);
        let (row, across) = self.row_place(position.line, position.column, &line, &measure);
        // `element_bounds` is the text area: the same origin the rows are drawn from.
        let x = across - px(self.scroll.x);
        let y = self.options.line_height * row as f32 - px(self.scroll.y);
        Some(Bounds::new(
            element_bounds.origin + point(x, y),
            size(self.char_width, self.options.line_height),
        ))
    }

    /// The reverse, used for things like dragging text into the editor. Not supported yet.
    fn character_index_for_point(
        &mut self,
        _point: Point<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<usize> {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::editor::tests::{click_in_the_editor, open_editor};
    use gpui::{Entity, TestAppContext, VisualTestContext};

    /// (text, cursor offset)
    fn state(editor: &Entity<Editor>, cx: &mut VisualTestContext) -> (String, usize) {
        editor.read_with(cx, |editor, _| {
            (editor.buffer.text(), editor.selection().head())
        })
    }

    #[gpui::test]
    fn typing_inserts_at_the_cursor(cx: &mut TestAppContext) {
        let (editor, cx) = open_editor("", cx);
        // Without the focus, typed text goes nowhere.
        cx.simulate_input("x");
        assert_eq!(state(&editor, cx), (String::new(), 0));

        click_in_the_editor(cx);
        cx.simulate_input("ab");
        assert_eq!(state(&editor, cx), ("ab".into(), 2));
        cx.simulate_keystrokes("left");
        cx.simulate_input("é");
        assert_eq!(state(&editor, cx), ("aéb".into(), 3));
    }

    #[gpui::test]
    fn enter_tab_backspace_and_delete_edit_the_text(cx: &mut TestAppContext) {
        let (editor, cx) = open_editor("aéb", cx);
        click_in_the_editor(cx);
        let mut after = |keys| {
            cx.simulate_keystrokes(keys);
            state(&editor, cx)
        };
        // Nothing before the start to delete.
        assert_eq!(after("backspace"), ("aéb".into(), 0));
        assert_eq!(after("right enter"), ("a\néb".into(), 2));
        assert_eq!(after("tab"), ("a\n\téb".into(), 3));
        // Delete and backspace take a whole character, whatever its size in bytes.
        assert_eq!(after("delete"), ("a\n\tb".into(), 3));
        assert_eq!(after("backspace backspace"), ("ab".into(), 1));
        // Nothing after the end either.
        assert_eq!(after("right delete"), ("ab".into(), 2));
    }

    #[gpui::test]
    fn tab_writes_spaces_in_a_text_indented_with_them(cx: &mut TestAppContext) {
        let (editor, cx) = open_editor("a {\n    b\n}\n", cx);
        click_in_the_editor(cx);
        let mut after = |keys| {
            cx.simulate_keystrokes(keys);
            state(&editor, cx).0
        };
        // Up to the next level, from wherever the cursor is.
        assert_eq!(after("cmd-down tab"), "a {\n    b\n}\n    ");
        assert_eq!(after("cmd-z up right tab"), "a {\n    b\n}   \n");
        assert_eq!(after("cmd-z up cmd-left tab"), "a {\n        b\n}\n");
        // In place of what is selected, and at every cursor, each from its own column.
        assert_eq!(after("cmd-z cmd-up shift-right tab"), "     {\n    b\n}\n");
        let each = after("cmd-z cmd-up right cmd-alt-down tab");
        assert_eq!(each, "a    {\n       b\n}\n");
    }

    #[gpui::test]
    fn a_windows_line_ending_is_deleted_as_one(cx: &mut TestAppContext) {
        let (editor, cx) = open_editor("a\r\nb", cx);
        click_in_the_editor(cx);
        cx.simulate_keystrokes("right delete");
        assert_eq!(state(&editor, cx), ("ab".into(), 1));
    }

    /// What macOS sends for the dead key `´` followed by `e`, and for an input method that
    /// refines its guess before committing.
    #[gpui::test]
    fn composing_marks_text_then_replaces_it(cx: &mut TestAppContext) {
        let (editor, cx) = open_editor("ab", cx);
        click_in_the_editor(cx);
        cx.simulate_keystrokes("right");
        let marked =
            |cx: &mut VisualTestContext| editor.read_with(cx, |editor, _| editor.marked.clone());

        editor.update_in(cx, |editor, window, cx| {
            editor.replace_and_mark_text_in_range(None, "´", Some(1..1), window, cx);
        });
        assert_eq!(state(&editor, cx), ("a´b".into(), 3));
        assert_eq!(marked(cx), Some(1..3));
        editor.update_in(cx, |editor, window, cx| {
            assert_eq!(editor.marked_text_range(window, cx), Some(1..2)); // in UTF-16
            editor.replace_text_in_range(None, "é", window, cx);
        });
        assert_eq!(state(&editor, cx), ("aéb".into(), 3));
        assert_eq!(marked(cx), None);

        // A composition that changes twice, then is committed.
        editor.update_in(cx, |editor, window, cx| {
            editor.replace_and_mark_text_in_range(None, "n", Some(1..1), window, cx);
            editor.replace_and_mark_text_in_range(None, "ni", Some(2..2), window, cx);
            assert_eq!(editor.buffer.text(), "aénib");
            editor.replace_text_in_range(None, "你", window, cx);
        });
        assert_eq!(state(&editor, cx), ("aé你b".into(), 6));

        // Moving the cursor while composing keeps what was composed, as typed.
        editor.update_in(cx, |editor, window, cx| {
            editor.replace_and_mark_text_in_range(None, "´", Some(1..1), window, cx);
        });
        cx.simulate_keystrokes("left");
        assert_eq!(marked(cx), None);
        assert_eq!(state(&editor, cx).0, "aé你´b");
    }

    #[gpui::test]
    fn the_system_addresses_text_in_utf16(cx: &mut TestAppContext) {
        // 🙂 is four bytes and two UTF-16 units.
        let (editor, cx) = open_editor("🙂ab", cx);
        click_in_the_editor(cx);
        cx.simulate_keystrokes("cmd-right");
        editor.update_in(cx, |editor, window, cx| {
            let selection = editor.selected_text_range(false, window, cx).unwrap();
            assert_eq!((selection.range, selection.reversed), (4..4, false));

            let mut adjusted = None;
            let text = editor.text_for_range(2..99, &mut adjusted, window, cx);
            assert_eq!((text.as_deref(), adjusted), (Some("ab"), Some(2..4)));

            // Replace the emoji, given as the units 0..2.
            editor.replace_text_in_range(Some(0..2), "x", window, cx);
            assert_eq!(editor.buffer.text(), "xab");
        });
        assert_eq!(utf16_to_byte("a🙂é", 0), 0);
        assert_eq!(utf16_to_byte("a🙂é", 1), 1);
        assert_eq!(utf16_to_byte("a🙂é", 3), 5);
        assert_eq!(utf16_to_byte("a🙂é", 9), 7);
    }

    #[gpui::test]
    fn composing_works_at_every_cursor(cx: &mut TestAppContext) {
        let (editor, cx) = open_editor("ab\ncd", cx);
        click_in_the_editor(cx);
        let cursors = xm_text::Selections::cursors([1, 4], 1).unwrap();
        editor.update(cx, |editor, cx| editor.set_selections(cursors, cx));
        let heads = |cx: &mut VisualTestContext| {
            editor.read_with(cx, |editor, _| {
                let heads = editor.selections().iter().map(|selection| selection.head());
                (editor.buffer.text(), heads.collect::<Vec<_>>())
            })
        };

        // The dead key shows at both, and the letter replaces it at both.
        editor.update_in(cx, |editor, window, cx| {
            editor.replace_and_mark_text_in_range(None, "´", Some(1..1), window, cx);
        });
        assert_eq!(heads(cx), ("a´b\nc´d".into(), vec![3, 8]));
        editor.update_in(cx, |editor, window, cx| {
            editor.replace_text_in_range(None, "é", window, cx);
        });
        assert_eq!(heads(cx), ("aéb\ncéd".into(), vec![3, 8]));

        // The system can name the range itself, as for the accents offered when a key is
        // held: the character before the primary cursor, so the one before each.
        editor.update_in(cx, |editor, window, cx| {
            editor.replace_text_in_range(Some(5..6), "ë", window, cx);
        });
        assert_eq!(heads(cx), ("aëb\ncëd".into(), vec![3, 8]));
    }
}
