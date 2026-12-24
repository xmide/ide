//! Completion: a list of what could be written at the cursor, to choose from.
//!
//! The editor does not know what could be written. When a letter of a word is typed, or
//! the user asks with a key, it says so with [`EditorEvent::CompletionsRequested`] and
//! keeps the question open while the cursor stays in that word. Whoever knows answers with
//! [`Editor::show_completions`], and the answer is taken only if the question is still
//! that one: an answer that comes late is dropped.
//!
//! While the question is open the items are filtered by what is typed, so typing on does
//! not ask again. Up and down move in the list, Enter and Tab write the chosen item, and
//! Escape closes it. So does anything that takes the cursor out of the word.

use std::ops::Range;
use xm_theme::OneLine;

use gpui::{
    AnyElement, Context, MouseButton, MouseDownEvent, Pixels, Window, deferred, div, prelude::*, px,
};
use xm_text::{Buffer, Movement, Selection};

use crate::editor::{Editor, EditorEvent};
use crate::popup::{Side, beside_line};
use crate::settings::{FONT_SIZE, LINE_HEIGHT};

/// The most items shown at once; the list moves to keep the chosen one in sight.
const MAX_ROWS: usize = 8;

/// The space over and under the items, and the border: what the list has besides them.
const PADDING: Pixels = xm_theme::POPUP_PADDING;
const BORDER: Pixels = xm_theme::POPUP_BORDER;
const ROW_HEIGHT: Pixels = px(26.0);

/// Something that could be written at the cursor. Its ranges are offsets of the text as
/// it was when completions were asked for; what is typed afterwards is accounted for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Completion {
    /// What the list shows.
    pub label: String,
    /// Shown dimmed after the label: a type, a module.
    pub detail: Option<String>,
    /// What the typed text is matched with, usually the label.
    pub filter: String,
    /// What choosing it writes, and in place of what: the range starts where the word
    /// being completed starts and usually ends at the cursor.
    pub edit: (Range<usize>, String),
    /// Other replacements that come with it, somewhere else in the text: an import.
    pub additional: Vec<(Range<usize>, String)>,
    /// Whether what it writes is a snippet (`snippet.rs`): it is written with its
    /// placeholders, and Tab goes through its stops.
    pub is_snippet: bool,
}

/// An open question: what could be written here?
pub(crate) struct Completions {
    /// Where the cursor was when it was asked.
    place: usize,
    /// Where the word the cursor was in starts. The question stays open while the cursor
    /// is in the word that starts here.
    word_start: usize,
    /// The answers so far.
    items: Vec<Completion>,
    /// Which of the items that match is chosen.
    chosen: usize,
}

/// Whether a word can have `c` in it.
pub(crate) fn in_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// The items whose filter text starts with what is written from where their edit starts
/// up to the cursor at `head`, whatever the case.
fn matching<'a>(session: &'a Completions, buffer: &Buffer, head: usize) -> Vec<&'a Completion> {
    let matches = |item: &&Completion| {
        let start = item.edit.0.start;
        if start > head {
            return false;
        }
        let typed = buffer.text_in_range(start..head).to_lowercase();
        item.filter.to_lowercase().starts_with(&typed)
    };
    session.items.iter().filter(matches).collect()
}

impl Editor {
    /// Asks whoever listens what could be written at the cursor. Only a code editor that
    /// can be written in, with one cursor and nothing selected, asks.
    pub(crate) fn ask_completions(&mut self, cx: &mut Context<Self>) {
        self.hide_completions(cx);
        let selection = self.selection();
        let writes = !self.single_line && !self.read_only;
        if !writes || self.selections.len() > 1 || !selection.is_empty() {
            return;
        }
        let place = selection.head();
        let column = self.buffer.offset_to_point(place).map_or(0, |at| at.column);
        let line = self.buffer.text_in_range(place - column..place);
        let word: usize = line
            .chars()
            .rev()
            .take_while(|c| in_word(*c))
            .map(char::len_utf8)
            .sum();
        self.completions = Some(Completions {
            place,
            word_start: place - word,
            items: Vec::new(),
            chosen: 0,
        });
        cx.emit(EditorEvent::CompletionsRequested(place));
    }

    /// Says which characters, besides the letters of a word, ask for completions when
    /// they are typed: the `.` after a value, in a language that has such a thing.
    pub fn set_completion_triggers(&mut self, triggers: Vec<char>) {
        self.completion_triggers = triggers;
    }

    /// `text` was just typed. A letter of a word, or one of the characters set to do so,
    /// asks for completions, unless they were asked for already.
    pub(crate) fn completions_after_typing(&mut self, text: &str, cx: &mut Context<Self>) {
        let asks = |c: char| in_word(c) || self.completion_triggers.contains(&c);
        let mut typed = text.chars();
        let letter = matches!((typed.next(), typed.next()), (Some(c), None) if asks(c));
        if letter && self.completions.is_none() {
            self.ask_completions(cx);
        }
    }

    /// The cursor went somewhere, or the text changed. The question stays open only while
    /// the one cursor is in the word it was asked in.
    pub(crate) fn completions_after_cursor(&mut self, cx: &mut Context<Self>) {
        let selection = self.selection();
        let head = selection.head();
        let Some(session) = &mut self.completions else {
            return;
        };
        let start = session.word_start;
        let in_the_word = self.selections.len() == 1
            && selection.is_empty()
            && head >= start
            && self.buffer.text_in_range(start..head).chars().all(in_word);
        if in_the_word {
            // What matches has changed: the first is the best again.
            session.chosen = 0;
            cx.notify();
        } else {
            self.hide_completions(cx);
        }
    }

    /// The place completions were asked for and are still wanted.
    pub fn completions_place(&self) -> Option<usize> {
        self.completions.as_ref().map(|session| session.place)
    }

    /// Gives the editor `items` for `place`, if completions are still wanted for that
    /// place; returns whether they are. A second answer for the same place is added after
    /// the first.
    pub fn show_completions(
        &mut self,
        place: usize,
        items: Vec<Completion>,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(session) = self.completions.as_mut().filter(|it| it.place == place) else {
            return false;
        };
        session.items.extend(items);
        cx.notify();
        true
    }

    /// The items the list shows now, those that match what is typed, and which is chosen.
    pub fn shown_completions(&self) -> (Vec<&Completion>, usize) {
        let head = self.selection().head();
        match &self.completions {
            Some(session) => (matching(session, &self.buffer, head), session.chosen),
            None => (Vec::new(), 0),
        }
    }

    /// Closes the list and forgets the question: an answer still on its way is not shown.
    pub(crate) fn hide_completions(&mut self, cx: &mut Context<Self>) {
        if self.completions.take().is_some() {
            cx.notify();
        }
    }

    /// Whether Escape has a list to close, or a question to take back.
    pub(crate) fn has_completions(&self) -> bool {
        self.completions.is_some()
    }

    /// Up and down move in the list while it shows, or else through the ways of making a
    /// call when several are shown; otherwise, and for any other movement, the cursor moves.
    pub(crate) fn move_cursor_or_choose(&mut self, movement: Movement, cx: &mut Context<Self>) {
        let shown = self.shown_completions().0.len();
        let step = match movement {
            Movement::Up => shown.saturating_sub(1),
            Movement::Down => 1,
            _ => 0,
        };
        match &mut self.completions {
            // Past either end it goes round.
            Some(session) if shown > 0 && step > 0 => {
                session.chosen = (session.chosen + step) % shown;
                cx.notify();
                return;
            }
            _ => {}
        }
        let vertical = matches!(movement, Movement::Up | Movement::Down);
        if !vertical || !self.choose_signature(movement == Movement::Down, cx) {
            self.move_cursor(movement, cx);
        }
    }

    /// Enter and Tab write the chosen item while the list shows; otherwise `insert` writes
    /// what the key does.
    pub(crate) fn complete_or(
        &mut self,
        insert: impl FnOnce(&mut Self, &mut Context<Self>),
        cx: &mut Context<Self>,
    ) {
        match self.shown_completions().0.is_empty() {
            true => insert(self, cx),
            false => self.apply_completion(None, cx),
        }
    }

    /// Writes an item, the one at `row` of the list or else the chosen one, as one undo
    /// step: its edit and those that come with it. The cursor ends after what it wrote.
    fn apply_completion(&mut self, row: Option<usize>, cx: &mut Context<Self>) {
        let head = self.selection().head();
        let Some(session) = self.completions.take() else {
            return;
        };
        let shown = matching(&session, &self.buffer, head);
        let Some(item) = shown.get(row.unwrap_or(session.chosen)) else {
            return;
        };
        // The ranges are of the text when it was asked. Since then text was typed, or
        // deleted, between that place and the cursor: what was after it has moved. What
        // was typed is part of the word being completed, so the item's own edit, when it
        // reaches that place, takes it too; no other edit does.
        let now = |offset: usize, with_typed: bool| match offset > session.place
            || (with_typed && offset == session.place)
        {
            true => offset + head - session.place,
            false => offset.min(head),
        };
        let main = now(item.edit.0.start, false)..now(item.edit.0.end, true);
        let now = |range: &Range<usize>| now(range.start, false)..now(range.end, false);
        // A snippet is written as it is there: with its placeholders, indented as the line.
        let snippet = item
            .is_snippet
            .then(|| self.snippet_at(&item.edit.1, main.clone(), cx));
        let written = match &snippet {
            Some(snippet) => snippet.text.as_str(),
            None => item.edit.1.as_str(),
        };
        let mut edits = vec![(main.clone(), written)];
        let others = item.additional.iter();
        edits.extend(others.map(|(range, text)| (now(range), text.as_str())));
        edits.sort_by_key(|(range, _)| range.start);
        // Where the main edit ends once those before it have made the text longer or
        // shorter.
        let before = edits.iter().filter(|(range, _)| range.start < main.start);
        let (added, removed) = before.fold((0, 0), |(added, removed), (range, text)| {
            (added + text.len(), removed + range.len())
        });
        let start = main.start + added - removed;
        let cursor = start + written.len();
        self.close_undo_group(cx);
        self.replace_each(edits, cx);
        self.selections = Selection::cursor(self.buffer.clip_offset(cursor)).into();
        // Its first stop is selected, to be filled in.
        self.fill(snippet.into_iter().map(|it| (it, start)).collect(), cx);
        self.close_undo_group(cx);
    }

    /// The list, under the start of the word being completed, or above it if there is no
    /// room below.
    pub(crate) fn render_completions(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let session = self.completions.as_ref()?;
        let (shown, chosen) = self.shown_completions();
        if shown.is_empty() {
            return None;
        }
        let place = self.buffer.offset_to_point(session.word_start).ok()?;
        let line_text = self.buffer.line_text(place.line).ok()?;
        let measure = self.measure_line(place.line, &line_text, self.char_width, window, cx);
        let (row, x) = self.row_place(place.line, place.column, &line_text, &measure);
        // The side is the one for all the items, not only for those that match now: the
        // list does not jump to the other while typing makes it shorter.
        let around = (PADDING + BORDER) * 2.0;
        let all = ROW_HEIGHT * session.items.len().min(MAX_ROWS) as f32 + around;
        let place = self.line_place(row, x, Side::Below(all));
        // No more rows than fit beside the line.
        let room = place.max_height(window.viewport_size().height) - around;
        let max_rows = ((room / ROW_HEIGHT) as usize).clamp(1, MAX_ROWS);

        let colors = xm_theme::colors(cx);
        let first = (chosen + 1).saturating_sub(max_rows);
        let rows = shown.iter().enumerate().skip(first).take(max_rows);
        let rows = rows.map(|(row, item)| {
            let detail = item
                .detail
                .clone()
                .map(|detail| div().text_color(colors.text_muted).one_line().child(detail));
            let choose = cx.listener(move |editor, _: &MouseDownEvent, _window, cx| {
                editor.apply_completion(Some(row), cx)
            });
            xm_theme::popup_row(row == chosen, cx)
                .gap_4()
                .justify_between()
                .h(ROW_HEIGHT)
                .flex_none()
                .on_mouse_down(MouseButton::Left, choose)
                .child(div().flex_none().child(item.label.clone()))
                .children(detail)
        });
        let rows: Vec<_> = rows.collect();
        let popup = xm_theme::popup(cx)
            .debug_selector(|| "completions".into())
            .occlude()
            // Not the size of the code: the rows have theirs.
            .text_size(FONT_SIZE)
            .line_height(LINE_HEIGHT)
            .min_w(px(200.0))
            .max_w(px(480.0))
            .p(PADDING)
            .flex()
            .flex_col()
            .overflow_hidden()
            .children(rows);
        let popup = beside_line(place, popup.into_any_element());
        Some(deferred(popup).with_priority(1).into_any_element())
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::rc::Rc;

    use gpui::{Entity, TestAppContext, VisualTestContext, size};

    use super::*;
    use crate::editor::tests::{click_in_the_editor, open_editor};

    fn item(label: &str, range: Range<usize>) -> Completion {
        Completion {
            is_snippet: false,
            label: label.to_owned(),
            detail: None,
            filter: label.to_owned(),
            edit: (range, label.to_owned()),
            additional: Vec::new(),
        }
    }

    /// An editor with the focus and the cursor at `cursor`, and the places it asks about.
    fn open<'a>(
        text: &str,
        cursor: usize,
        cx: &'a mut TestAppContext,
    ) -> (
        Entity<Editor>,
        Rc<RefCell<Vec<usize>>>,
        &'a mut VisualTestContext,
    ) {
        let (editor, cx) = open_editor(text, cx);
        let asked = Rc::new(RefCell::new(Vec::new()));
        cx.update(|_, cx| {
            let asked = asked.clone();
            cx.subscribe(&editor, move |_, event: &EditorEvent, _| {
                if let EditorEvent::CompletionsRequested(place) = event {
                    asked.borrow_mut().push(*place);
                }
            })
            .detach();
        });
        click_in_the_editor(cx);
        editor.update(cx, |editor, cx| {
            editor.set_selections(Selection::cursor(cursor).into(), cx)
        });
        (editor, asked, cx)
    }

    /// The labels the list shows and which is chosen.
    fn shown(editor: &Entity<Editor>, cx: &mut VisualTestContext) -> (Vec<String>, usize) {
        cx.run_until_parked();
        editor.read_with(cx, |editor, _| {
            let (items, chosen) = editor.shown_completions();
            let labels = items.iter().map(|item| item.label.clone());
            (labels.collect(), chosen)
        })
    }

    fn text_and_cursor(editor: &Entity<Editor>, cx: &mut VisualTestContext) -> (String, usize) {
        editor.read_with(cx, |editor, _| {
            (editor.buffer().text(), editor.selection().head())
        })
    }

    fn labels(labels: &[&str]) -> Vec<String> {
        labels.iter().map(ToString::to_string).collect()
    }

    #[gpui::test]
    fn typing_a_word_asks_once_and_the_list_follows_what_is_typed(cx: &mut TestAppContext) {
        let (editor, asked, cx) = open("\nend", 0, cx);
        let answer = |place: usize, items: Vec<Completion>, cx: &mut VisualTestContext| {
            editor.update(cx, |editor, cx| editor.show_completions(place, items, cx))
        };

        cx.simulate_input("p");
        assert_eq!(*asked.borrow(), [1]);
        assert_eq!(shown(&editor, cx), (labels(&[]), 0));
        // An answer about another place is not for this question.
        assert!(!answer(0, vec![item("past", 0..0)], cx));
        let mut pair = item("Pair", 0..1);
        pair.detail = Some("struct".to_owned());
        let items = vec![item("print", 0..1), item("println", 0..1), pair];
        assert!(answer(1, items, cx));
        // Another answer for the same place goes after; what does not match is not shown.
        assert!(answer(1, vec![item("zeta", 0..1), item("pry", 0..1)], cx));
        let all = labels(&["print", "println", "Pair", "pry"]);
        assert_eq!(shown(&editor, cx), (all.clone(), 0));

        // Typing on filters without asking again, and deleting brings them back.
        cx.simulate_keystrokes("down");
        cx.simulate_input("r");
        assert_eq!(*asked.borrow(), [1]);
        let fewer = labels(&["print", "println", "pry"]);
        assert_eq!(shown(&editor, cx), (fewer, 0));
        cx.simulate_keystrokes("backspace");
        assert_eq!(shown(&editor, cx), (all.clone(), 0));

        // The arrows move in the list, round its ends, and leave the cursor where it is.
        cx.simulate_keystrokes("down down");
        assert_eq!(shown(&editor, cx).1, 2);
        cx.simulate_keystrokes("down down");
        assert_eq!(shown(&editor, cx).1, 0);
        cx.simulate_keystrokes("up up");
        assert_eq!(shown(&editor, cx).1, 2);
        assert_eq!(text_and_cursor(&editor, cx), ("p\nend".to_owned(), 1));

        // Enter writes the chosen one in place of what was typed, as one undo step.
        cx.simulate_keystrokes("enter");
        assert_eq!(text_and_cursor(&editor, cx), ("Pair\nend".to_owned(), 4));
        assert_eq!(shown(&editor, cx), (labels(&[]), 0));
        assert!(editor.read_with(cx, |editor, _| editor.completions_place().is_none()));
        cx.simulate_keystrokes("cmd-z");
        assert_eq!(text_and_cursor(&editor, cx), ("p\nend".to_owned(), 1));
    }

    #[gpui::test]
    fn the_list_is_under_its_line_or_above_it_with_no_room(cx: &mut TestAppContext) {
        let (editor, _, cx) = open(&"\n".repeat(60), 0, cx);
        // Asks at the start of an empty line, with ten answers. The list and its line.
        let ask = |line: usize, height: f32, cx: &mut VisualTestContext| {
            cx.simulate_resize(size(px(700.0), px(height)));
            editor.update(cx, |editor, cx| {
                editor.set_selections(Selection::cursor(line).into(), cx)
            });
            cx.simulate_keystrokes("ctrl-space");
            let items = (0..10).map(|n| item(&format!("a{n}"), line..line));
            let items = items.collect();
            assert!(editor.update(cx, |editor, cx| editor.show_completions(line, items, cx)));
        };
        let drawn = |line: usize, cx: &mut VisualTestContext| {
            cx.run_until_parked();
            let list = cx.debug_bounds("completions").unwrap();
            let line = editor.read_with(cx, |editor, _| {
                editor.line_place(line, px(0.0), Side::Above).line
            });
            (list, line)
        };
        let rows = |rows: usize| ROW_HEIGHT * rows as f32 + (PADDING + BORDER) * 2.0;

        ask(0, 500.0, cx);
        let (list, line) = drawn(0, cx);
        assert_eq!((list.top(), list.size.height), (line.end, rows(MAX_ROWS)));
        cx.simulate_keystrokes("escape");

        // Above the last line in sight, and still there, by the line, with one item left.
        ask(20, 500.0, cx);
        let (list, line) = drawn(20, cx);
        assert!(line.end + rows(MAX_ROWS) > px(500.0));
        assert_eq!((list.bottom(), list.size.height), (line.start, rows(8)));
        cx.simulate_input("a");
        cx.simulate_input("7");
        let (list, line) = drawn(20, cx);
        assert!(line.end + rows(1) < px(500.0));
        assert_eq!((list.bottom(), list.size.height), (line.start, rows(1)));
        cx.simulate_keystrokes("backspace backspace escape");

        // In a low window, as many items as fit beside the line.
        ask(0, 120.0, cx);
        let (list, line) = drawn(0, cx);
        assert!(
            list.top() == line.end && list.bottom() <= px(120.0),
            "{list:?}"
        );
        assert!(list.size.height < rows(MAX_ROWS) && list.size.height > rows(1));
    }

    #[gpui::test]
    fn a_snippet_item_is_written_with_its_stops(cx: &mut TestAppContext) {
        use crate::indent::tests::state;
        let (editor, _, cx) = open("use a;\n\tx.\n", 10, cx);
        let answer = |place: usize, items: Vec<Completion>, cx: &mut VisualTestContext| {
            editor.update(cx, |editor, cx| editor.show_completions(place, items, cx))
        };
        // Over the word being completed, after the edit that comes with it, and its
        // lines indented as the one it is in.
        cx.simulate_keystrokes("ctrl-space");
        let mut each = item("each", 10..10);
        each.edit.1 = "each(|${1:it}| {\n\t$0\n})".to_owned();
        each.is_snippet = true;
        each.additional = vec![(7..7, "use each;\n".to_owned())];
        // Plain text that looks like a snippet is written as it is.
        let mut plain = item("eaten", 10..10);
        plain.edit.1 = "eat(${1:it})".to_owned();
        assert!(answer(10, vec![each.clone(), plain], cx));
        cx.simulate_input("e");
        cx.simulate_input("a");
        cx.simulate_keystrokes("enter");
        let written = "use a;\nuse each;\n\tx.each(|[it>| {\n\t\t\n\t})\n";
        assert_eq!(state(&editor, cx), written);
        assert!(editor.read_with(cx, |editor, _| editor.fills_snippet()));
        cx.simulate_input("card");
        cx.simulate_keystrokes("tab");
        let filled = "use a;\nuse each;\n\tx.each(|card| {\n\t\t|\n\t})\n";
        assert_eq!(state(&editor, cx), filled);
        // One step back for what was typed in it, one for the item with all it wrote.
        cx.simulate_keystrokes("cmd-z");
        assert_eq!(state(&editor, cx), written);
        cx.simulate_keystrokes("cmd-z");
        assert_eq!(state(&editor, cx), "use a;\n\tx.ea|\n");

        cx.simulate_keystrokes("ctrl-space");
        let mut plain = item("eaten", 10..12);
        plain.edit.1 = "eat(${1:it})".to_owned();
        assert!(answer(12, vec![plain], cx));
        cx.simulate_keystrokes("enter");
        assert_eq!(state(&editor, cx), "use a;\n\tx.eat(${1:it})|\n");
        assert!(!editor.read_with(cx, |editor, _| editor.fills_snippet()));
    }

    #[gpui::test]
    fn the_key_asks_and_an_item_is_written_with_what_comes_with_it(cx: &mut TestAppContext) {
        let (editor, asked, cx) = open("use a;\n\n", 8, cx);
        let answer = |place: usize, items: Vec<Completion>, cx: &mut VisualTestContext| {
            editor.update(cx, |editor, cx| editor.show_completions(place, items, cx))
        };
        let place = |cx: &mut VisualTestContext| {
            editor.read_with(cx, |editor, _| editor.completions_place())
        };

        // The key asks where nothing is typed yet. What is typed after it is replaced
        // too, and the edit before it moves where the cursor ends.
        cx.simulate_keystrokes("ctrl-space");
        assert_eq!((asked.borrow().clone(), place(cx)), (vec![8], Some(8)));
        let mut map = item("HashMap", 8..8);
        map.additional = vec![(7..7, "use map;\n".to_owned())];
        assert!(answer(8, vec![item("hash", 8..8), map], cx));
        cx.simulate_input("h");
        cx.simulate_input("a");
        assert_eq!(shown(&editor, cx), (labels(&["hash", "HashMap"]), 0));
        cx.simulate_keystrokes("down tab");
        let written = "use a;\nuse map;\n\nHashMap".to_owned();
        assert_eq!(text_and_cursor(&editor, cx), (written, 24));
        cx.simulate_keystrokes("cmd-z");
        assert_eq!(
            text_and_cursor(&editor, cx),
            ("use a;\n\nha".to_owned(), 10)
        );
        assert_eq!((asked.borrow().len(), place(cx)), (1, None));

        // Escape takes the question back: its answer comes too late.
        cx.simulate_input("s");
        assert_eq!((asked.borrow().clone(), place(cx)), (vec![8, 11], Some(11)));
        cx.simulate_keystrokes("escape");
        assert_eq!(place(cx), None);
        assert!(!answer(11, vec![item("hash", 8..11)], cx));
        // So does typing what is not of a word, and moving the cursor out of the word.
        cx.simulate_input("h");
        assert!(answer(12, vec![item("hash", 8..12)], cx));
        cx.simulate_input(" ");
        assert_eq!((shown(&editor, cx).0, place(cx)), (labels(&[]), None));
        cx.simulate_input("h");
        assert_eq!(place(cx), Some(14));
        cx.simulate_keystrokes("left left");
        assert_eq!(place(cx), None);
        // A character set to ask does, and the word after it goes on with that question.
        cx.simulate_input(".");
        assert_eq!(asked.borrow().len(), 4);
        editor.update(cx, |editor, _| editor.set_completion_triggers(vec!['.']));
        cx.simulate_keystrokes("backspace");
        cx.simulate_input(".");
        cx.simulate_input("h");
        assert_eq!((asked.borrow().len(), place(cx)), (5, Some(13)));
        cx.simulate_keystrokes("backspace backspace");
        // With no list, enter and the arrows are what they always were.
        cx.simulate_keystrokes("enter up");
        let typed = "use a;\n\nhash\n h".to_owned();
        assert_eq!(text_and_cursor(&editor, cx), (typed, 8));
    }
}
