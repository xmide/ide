//! Signature help: how the call being written can be made, in a popup above its line, with
//! the parameter the cursor is at marked.
//!
//! The editor does not know the calls of a language. Whoever does says after which
//! characters there may be something to show ([`Editor::set_signature_triggers`]: the `(`
//! that starts a call, the `,` that goes on with it). When one of them is typed, or a key
//! asks, the editor says so with [`EditorEvent::SignatureHelpRequested`], and it is answered
//! with [`Editor::show_signatures`]. While the question is open the editor asks again
//! wherever the cursor goes, so that the popup follows it from one parameter to the next;
//! an answer with no signatures, which is what a place outside every call gets, closes the
//! popup, and so does Escape. An answer for a place the cursor has left is dropped.
//!
//! A call that can be made in several ways shows one at a time, and which of how many; up
//! and down go from one to the next, unless a list of completions is open, which has them.

use std::ops::Range;

use gpui::{AnyElement, Context, FontWeight, HighlightStyle, StyledText, Window, deferred, div};
use gpui::{prelude::*, px};

use crate::editor::{Editor, EditorEvent};
use crate::hover::plain_lines;
use crate::popup::{Side, beside_line};
use crate::settings::{FONT_SIZE, LINE_HEIGHT};

/// One way a call can be made.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Signature {
    /// As it is written: `deal(cards: number, to: string)`.
    pub label: String,
    /// The bytes of the label that are the parameter the cursor is at, if it is at one.
    pub parameter: Option<Range<usize>>,
    /// What there is to say about that parameter and the call.
    pub documentation: Option<String>,
}

/// The question that is open, and its last answer.
struct Session {
    /// Where the cursor was when it was last asked.
    place: usize,
    /// Where the popup is: where it was first asked, while the cursor is on that line.
    anchor: usize,
    signatures: Vec<Signature>,
    chosen: usize,
    /// Whether the user chose it: then it stays while the answers have as many.
    picked: bool,
}

#[derive(Default)]
pub(crate) struct SignatureHelp {
    triggers: Vec<char>,
    session: Option<Session>,
}

impl Editor {
    /// Says after which typed characters there may be a signature to show.
    pub fn set_signature_triggers(&mut self, triggers: Vec<char>) {
        self.signature.triggers = triggers;
    }

    /// Asks whoever listens how the call the cursor is in can be made. Only a code editor
    /// with one cursor and nothing selected asks; another closes the popup.
    pub fn ask_signature(&mut self, cx: &mut Context<Self>) {
        let selection = self.selection();
        if self.single_line || self.selections.len() > 1 || !selection.is_empty() {
            return self.hide_signature(cx);
        }
        let place = selection.head();
        match &mut self.signature.session {
            Some(session) => {
                session.place = place;
                session.anchor = session.anchor.min(place);
            }
            None => {
                self.signature.session = Some(Session {
                    place,
                    anchor: place,
                    signatures: Vec::new(),
                    chosen: 0,
                    picked: false,
                })
            }
        }
        cx.emit(EditorEvent::SignatureHelpRequested(place));
    }

    /// `text` was just typed. One of the characters set to do so asks for the signature,
    /// unless the cursor getting there already did.
    pub(crate) fn signature_after_typing(&mut self, text: &str, cx: &mut Context<Self>) {
        let mut typed = text.chars();
        let triggers = &self.signature.triggers;
        let asks = matches!((typed.next(), typed.next()), (Some(c), None) if triggers.contains(&c));
        let head = self.selection().head();
        let asked = self.signature_place() == Some(head);
        if asks && !asked {
            self.ask_signature(cx);
        }
    }

    /// The cursor went somewhere, or the text changed: while the question is open, it is
    /// asked again for where the cursor is now.
    pub(crate) fn signature_after_cursor(&mut self, cx: &mut Context<Self>) {
        if self.signature.session.is_some() {
            self.ask_signature(cx);
        }
    }

    /// The place the signature was asked for and is still wanted.
    pub fn signature_place(&self) -> Option<usize> {
        self.signature.session.as_ref().map(|session| session.place)
    }

    /// Gives the editor the ways the call at `place` can be made, and which of them it is
    /// taken to be, if that is still the place in question; returns whether it is. None
    /// closes the popup: the place is in no call.
    pub fn show_signatures(
        &mut self,
        place: usize,
        signatures: Vec<Signature>,
        active: usize,
        cx: &mut Context<Self>,
    ) -> bool {
        let session = self.signature.session.as_mut();
        let Some(session) = session.filter(|session| session.place == place) else {
            return false;
        };
        if signatures.is_empty() {
            self.hide_signature(cx);
            return true;
        }
        let keeps = session.picked && session.signatures.len() == signatures.len();
        if !keeps {
            session.picked = false;
            session.chosen = active.min(signatures.len() - 1);
        }
        session.signatures = signatures;
        cx.notify();
        true
    }

    /// What the popup shows: the signature with its parameter in brackets, which one it is
    /// counting from one, and of how many.
    pub fn shown_signature(&self) -> Option<(String, usize, usize)> {
        let session = self.signature.session.as_ref()?;
        let signature = session.signatures.get(session.chosen)?;
        let mut label = signature.label.clone();
        if let Some(parameter) = &signature.parameter {
            label.insert(parameter.end, ']');
            label.insert(parameter.start, '[');
        }
        Some((label, session.chosen + 1, session.signatures.len()))
    }

    /// Closes the popup and forgets the question: an answer still on its way is not shown.
    pub(crate) fn hide_signature(&mut self, cx: &mut Context<Self>) {
        if self.signature.session.take().is_some() {
            cx.notify();
        }
    }

    /// Whether Escape has a popup to close, or a question to take back.
    pub(crate) fn has_signature(&self) -> bool {
        self.signature.session.is_some()
    }

    /// Goes to the next way of making the call (`forward`) or the one before, round past
    /// either end. Returns whether there are several to go through.
    pub(crate) fn choose_signature(&mut self, forward: bool, cx: &mut Context<Self>) -> bool {
        let Some(session) = &mut self.signature.session else {
            return false;
        };
        let several = session.signatures.len();
        if several < 2 {
            return false;
        }
        let step = if forward { 1 } else { several - 1 };
        session.chosen = (session.chosen + step) % several;
        session.picked = true;
        cx.notify();
        true
    }

    /// The popup, just above the line of the cursor, or below it with no room above.
    pub(crate) fn render_signature(
        &self,
        window: &mut Window,
        cx: &Context<Self>,
    ) -> Option<AnyElement> {
        let session = self.signature.session.as_ref()?;
        let signature = session.signatures.get(session.chosen)?;
        let cursor = self.buffer.offset_to_point(session.place).ok()?;
        let anchor = self.buffer.offset_to_point(session.anchor).ok()?;
        // Where it was first asked, so that it stays still while the call is written.
        let place = if anchor.line == cursor.line {
            anchor
        } else {
            cursor
        };
        let line_text = self.buffer.line_text(place.line).ok()?;
        let measure = self.measure_line(place.line, &line_text, self.char_width, window, cx);
        let (row, x) = self.row_place(place.line, place.column, &line_text, &measure);
        let place = self.line_place(row, x, Side::Above);

        let colors = xm_theme::colors(cx);
        let marked = signature.parameter.clone().map(|parameter| {
            let style = HighlightStyle {
                color: Some(colors.accent),
                font_weight: Some(FontWeight::BOLD),
                ..HighlightStyle::default()
            };
            (parameter, style)
        });
        let label = StyledText::new(signature.label.clone()).with_highlights(marked);
        let label = div()
            .font_family(self.options.font_family.clone())
            .child(label);
        let several = session.signatures.len();
        let which = (several > 1).then(|| {
            let which = format!("{}/{several}", session.chosen + 1);
            div().flex_none().text_color(colors.text_muted).child(which)
        });
        let about = signature.documentation.as_ref().map(|about| {
            let lines = plain_lines(about, &self.options.font_family);
            let lines = div().flex().flex_col().children(lines);
            lines.pt(px(6.0)).text_color(colors.text_muted)
        });
        let room = place.max_height(window.viewport_size().height);
        let popup = xm_theme::popup(cx)
            .debug_selector(|| "signature-popup".into())
            .occlude()
            // Not the size of the code, which can be very large.
            .text_size(FONT_SIZE)
            .line_height(LINE_HEIGHT)
            .max_w(px(560.0))
            .max_h(room.min(px(240.0)))
            .overflow_hidden()
            .px(px(12.0))
            .py(px(8.0))
            .flex()
            .flex_col()
            .child(
                div()
                    .flex()
                    .gap_4()
                    .justify_between()
                    .child(label)
                    .children(which),
            )
            .children(about);
        let popup = beside_line(place, popup.into_any_element());
        Some(deferred(popup).with_priority(1).into_any_element())
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::rc::Rc;

    use gpui::{TestAppContext, size};

    use super::*;
    use crate::editor::tests::{click_in_the_editor, open_editor};
    use xm_text::Selection;

    fn way(label: &str, parameter: Option<Range<usize>>) -> Signature {
        Signature {
            label: label.into(),
            parameter,
            documentation: Some("Deals the cards.".into()),
        }
    }

    #[gpui::test]
    fn the_signature_is_asked_for_after_its_characters_and_follows_the_cursor(
        cx: &mut TestAppContext,
    ) {
        let (editor, cx) = open_editor("deal\nnext", cx);
        cx.simulate_resize(size(px(800.0), px(600.0)));
        click_in_the_editor(cx);
        let asked = Rc::new(RefCell::new(Vec::new()));
        let seen = asked.clone();
        cx.update(|_, cx| {
            cx.subscribe(&editor, move |_, event: &EditorEvent, _| {
                if let EditorEvent::SignatureHelpRequested(place) = event {
                    seen.borrow_mut().push(*place);
                }
            })
            .detach();
        });
        let asked = move || std::mem::take(&mut *asked.borrow_mut());
        let shown = |cx: &mut gpui::VisualTestContext| {
            cx.run_until_parked();
            let shown = editor.read_with(cx, |editor, _| editor.shown_signature());
            // What was drawn once stays known to the test, so only that it is drawn.
            assert!(shown.is_none() || cx.debug_bounds("signature-popup").is_some());
            shown.map(|(label, which, several)| format!("{label} {which}/{several}"))
        };
        let answer = |place: usize, ways: Vec<Signature>, cx: &mut gpui::VisualTestContext| {
            editor.update(cx, |editor, cx| editor.show_signatures(place, ways, 0, cx))
        };
        editor.update(cx, |editor, cx| {
            editor.set_signature_triggers(vec!['(', ',']);
            editor.set_selections(Selection::cursor(4).into(), cx);
        });

        // A letter asks nothing; the character that starts a call does, once, though it
        // brings its closing one.
        cx.simulate_input("x");
        assert_eq!(asked(), [0usize; 0]);
        cx.simulate_input("(");
        assert_eq!(asked(), [6]);
        assert_eq!(shown(cx), None);
        let ways = || {
            vec![
                way("deal(cards, to)", Some(5..10)),
                way("deal(all)", Some(5..8)),
            ]
        };
        assert!(answer(6, ways(), cx));
        assert_eq!(shown(cx).as_deref(), Some("deal([cards], to) 1/2"));
        // The popup is above the line of the call, which is the first: no room, so below.
        let popup = cx.debug_bounds("signature-popup").unwrap();
        assert!(popup.top() > px(0.0) && popup.size.height > px(30.0));

        // While it shows, what is typed and where the cursor goes ask again, and an answer
        // for a place it has left is dropped.
        cx.simulate_input("1");
        assert_eq!(asked(), [7]);
        assert!(!answer(6, vec![way("late()", None)], cx));
        cx.simulate_input(",");
        assert_eq!(asked(), [8]);
        let second = vec![way("deal(cards, to)", Some(12..14)), way("deal(all)", None)];
        assert!(answer(8, second.clone(), cx));
        assert_eq!(shown(cx).as_deref(), Some("deal(cards, [to]) 1/2"));

        // Down and up go through the ways, round, and the one chosen stays when the
        // cursor moves on.
        cx.simulate_keystrokes("down");
        assert_eq!(shown(cx).as_deref(), Some("deal(all) 2/2"));
        cx.simulate_keystrokes("down");
        assert_eq!(shown(cx).as_deref(), Some("deal(cards, [to]) 1/2"));
        cx.simulate_keystrokes("up");
        assert_eq!(shown(cx).as_deref(), Some("deal(all) 2/2"));
        cx.simulate_keystrokes("left");
        assert_eq!(asked(), [7]);
        assert!(answer(7, ways(), cx));
        assert_eq!(shown(cx).as_deref(), Some("deal([all]) 2/2"));

        // Outside the call there is nothing to show, and nothing is asked any more.
        cx.simulate_keystrokes("right right right");
        assert_eq!(asked(), [8, 9, 10]);
        assert!(answer(10, Vec::new(), cx));
        assert_eq!(shown(cx), None);
        cx.simulate_keystrokes("left");
        assert_eq!(asked(), [0usize; 0]);

        // The key asks too, Escape closes it, and with one way up and down move the cursor.
        editor.update(cx, |editor, cx| editor.ask_signature(cx));
        assert_eq!(asked(), [9]);
        assert!(answer(9, vec![way("deal(all)", None)], cx));
        assert_eq!(shown(cx).as_deref(), Some("deal(all) 1/1"));
        cx.simulate_keystrokes("down");
        assert_eq!(asked(), [14]);
        assert!(answer(14, vec![way("deal(all)", None)], cx));
        cx.simulate_keystrokes("escape");
        assert_eq!(shown(cx), None);
        assert!(!answer(14, ways(), cx));
        assert_eq!(asked(), [0usize; 0]);
    }
}
