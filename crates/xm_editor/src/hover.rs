//! Hover: what is known about the place the pointer rests on, shown in a popup by it.
//!
//! The editor does not know what there is to say about a place. It notices that the pointer
//! has rested on a word for a moment, or that the user asked with a key for the place of
//! the cursor, and says so with [`EditorEvent::HoverRequested`]. Whoever knows answers with
//! [`Editor::show_hover`], and the answer is shown only if that place is still the one in
//! question: an answer that comes late is dropped. The popup goes away when the pointer
//! moves off the word, unless it goes to the popup, when the cursor moves or something is
//! typed, when the text is scrolled, and on Escape. An answer longer than the popup is
//! scrolled in it.
//!
//! What the decorations of the text say about themselves (see `decorations`) is shown the
//! same way, and that the editor does know: the hover of a styled range is added to the
//! answers for a word in it, and the hover of a text drawn after or inside a line is shown
//! when the pointer rests on that text, with nothing asked.

use std::ops::Range;
use std::time::Duration;

use gpui::{
    AnyElement, App, Context, Pixels, ScrollHandle, SharedString, Task, Window, deferred, div,
    prelude::*, px,
};
use xm_text::Selection;

use crate::decorations::{DecorationClicked, DecorationOwner};
use crate::editor::{Editor, EditorEvent};
use crate::measure::LineMeasure;
use crate::popup::{Side, beside_line};
use crate::settings::{FONT_FAMILY, LINE_HEIGHT};

/// How long the pointer rests on a word before hover is asked for.
pub const HOVER_DELAY: Duration = Duration::from_millis(400);

/// The tallest the popup is, even with more room. What does not fit is scrolled.
const MAX_HEIGHT: Pixels = px(400.0);

/// The most lines of an answer that are shown: all are laid out each time the editor is
/// drawn, so one without an end would stop it.
const MAX_LINES: usize = 1000;

/// What the pointer is on that hover can be about.
#[derive(Clone, Debug, PartialEq)]
enum Target {
    /// A word of the text.
    Word(Range<usize>),
    /// A text a feature drew after the line that ends at `place`, or inside a line in
    /// front of the character at `place`.
    Drawn {
        owner: DecorationOwner,
        inline: bool,
        place: usize,
    },
}

/// A text a feature drew after or inside a line, under the pointer.
pub(crate) struct DrawnText {
    target: Target,
    hover: Option<SharedString>,
    action: Option<SharedString>,
}

/// Where an editor is with hover.
#[derive(Default)]
pub(crate) struct Hover {
    /// What the pointer is on, if it is on a word or on a drawn text.
    target: Option<Target>,
    /// What is shown is a drawn text's own hover: nobody was asked, and no answer is taken.
    own: bool,
    /// Runs while the pointer rests on that word, until hover is asked for.
    rest: Option<Task<()>>,
    /// The place hover was asked for and not yet dismissed.
    place: Option<usize>,
    /// What is shown for that place, once it is known.
    text: Option<SharedString>,
    /// How far the popup is scrolled, and where it was last drawn.
    scroll: ScrollHandle,
}

impl Editor {
    /// Whether a point of the window is on the hover popup.
    pub(crate) fn on_hover_popup(&self, position: gpui::Point<Pixels>) -> bool {
        self.hover.text.is_some() && self.hover.scroll.bounds().contains(&position)
    }

    /// The word under a point of the window and the offset of the character there. `None`
    /// off the text: past the end of a line or of the text, on blank space, in the gutter.
    fn word_under(
        &self,
        position: gpui::Point<Pixels>,
        window: &Window,
        cx: &App,
    ) -> Option<(Range<usize>, usize)> {
        let x = position.x - self.text_origin.x;
        let y = f32::from(position.y - self.text_origin.y) + self.scroll.y;
        let line = (y / f32::from(LINE_HEIGHT)).floor();
        if x < px(0.0) || line < 0.0 || line as usize >= self.buffer.line_count() {
            return None;
        }
        let offset = self.offset_at(position, false, window, cx);
        let under = self
            .buffer
            .text_in_range(offset..self.buffer.next_offset(offset));
        let under = under
            .chars()
            .next()
            .filter(|under| !under.is_whitespace())?;
        let word = Selection::word_at(offset, &self.buffer).range();
        // Past the end of a line the nearest place is the end, with nothing under it.
        (under != '\n' && word.contains(&offset)).then_some((word, offset))
    }

    /// The text a feature drew after or inside a line that is under a point of the window.
    fn drawn_text_under(
        &self,
        position: gpui::Point<Pixels>,
        window: &Window,
        cx: &App,
    ) -> Option<DrawnText> {
        let x = position.x - self.text_origin.x + px(self.scroll.x);
        let y = f32::from(position.y - self.text_origin.y) + self.scroll.y;
        let line = (y / f32::from(LINE_HEIGHT)).floor();
        if x < px(0.0) || line < 0.0 || line as usize >= self.buffer.line_count() {
            return None;
        }
        let line = line as usize;
        let decorations = &self.document().read(cx).decorations;
        if decorations.is_empty() {
            return None;
        }
        let text = self.buffer.line_text(line).ok()?;
        let start = self.buffer.point_to_offset(xm_text::Point::new(line, 0));
        let start = start.ok()?;
        let measure = self.measure_line(line, &text, self.char_width, window, cx);
        let inline = decorations.inline_owned_in(start, text.len()).into_iter();
        let mut inline = inline.zip(measure.inset_spans());
        if let Some(((owner, inline), _)) = inline.find(|(_, span)| span.contains(&x)) {
            let (owner, place) = (owner.clone(), inline.offset);
            return Some(DrawnText {
                target: Target::Drawn {
                    owner,
                    inline: true,
                    place,
                },
                hover: inline.hover.clone(),
                action: inline.action.clone(),
            });
        }
        // After the line, each behind its gap: as `render` lays them out.
        let mut left = measure.width();
        for (owner, after) in decorations.owned_texts_after(line) {
            left += self.char_width * crate::editor::LINE_TEXT_GAP as f32;
            let width = LineMeasure::new(&after.text, self.char_width, window).width();
            if (left..left + width).contains(&x) {
                let (owner, place) = (owner.clone(), start + text.len());
                return Some(DrawnText {
                    target: Target::Drawn {
                        owner,
                        inline: false,
                        place,
                    },
                    hover: after.hover.clone(),
                    action: after.action.clone(),
                });
            }
            left += width;
        }
        None
    }

    /// A press of the left button at `position`: if it is on a drawn text that has an
    /// action, says so to whoever listens and returns true. The click is then not the
    /// text's: the cursor stays where it is.
    pub(crate) fn click_drawn_text(
        &mut self,
        position: gpui::Point<Pixels>,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(DrawnText {
            target: Target::Drawn { owner, .. },
            action: Some(action),
            ..
        }) = self.drawn_text_under(position, window, cx)
        else {
            return false;
        };
        cx.emit(DecorationClicked { owner, action });
        true
    }

    /// The pointer is at `position` of the window, or not over this editor's text. Resting
    /// on a word asks for hover, and resting on a drawn text shows its own; leaving it
    /// takes away what was shown for it.
    pub(crate) fn pointer_moved(
        &mut self,
        position: Option<gpui::Point<Pixels>>,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let drawn = position.and_then(|position| self.drawn_text_under(position, window, cx));
        let under = match drawn {
            Some(_) => None,
            None => position.and_then(|position| self.word_under(position, window, cx)),
        };
        let word = under.as_ref().map(|(word, _)| Target::Word(word.clone()));
        let target = drawn.as_ref().map(|drawn| drawn.target.clone()).or(word);
        if target == self.hover.target {
            return;
        }
        self.hide_hover(cx);
        self.hover.target = target;
        let own = drawn.and_then(|drawn| match drawn.target {
            Target::Drawn { place, .. } => drawn.hover.map(|hover| (place, hover)),
            Target::Word(_) => None,
        });
        if own.is_none() && under.is_none() {
            return;
        }
        self.hover.rest = Some(cx.spawn(async move |editor, cx| {
            cx.background_executor().timer(HOVER_DELAY).await;
            let _ = editor.update(cx, |editor, cx| match (own, under) {
                (Some((place, text)), _) => {
                    let hover = &mut editor.hover;
                    (hover.rest, hover.place, hover.text) = (None, Some(place), Some(text));
                    hover.own = true;
                    cx.notify();
                }
                (None, Some((_, offset))) => editor.ask_hover(offset, cx),
                (None, None) => {}
            });
        }));
    }

    /// Asks whoever listens what there is to say about `place`.
    fn ask_hover(&mut self, place: usize, cx: &mut Context<Self>) {
        self.hover.rest = None;
        self.hover.place = Some(place);
        self.hover.text = None;
        self.hover.scroll = ScrollHandle::new();
        cx.emit(EditorEvent::HoverRequested(place));
        // What the decorations of that place say is known here.
        let decorations = &self.document().read(cx).decorations;
        let said: Vec<_> = decorations.hovers_at(place).cloned().collect();
        for text in said {
            self.show_hover(place, &text, cx);
        }
        cx.notify();
    }

    /// Asks for hover where the cursor is: what the key does.
    pub(crate) fn ask_hover_at_cursor(&mut self, cx: &mut Context<Self>) {
        self.ask_hover(self.selection().head(), cx);
    }

    /// The place hover is wanted for now: asked for, and not dismissed since.
    pub fn hover_place(&self) -> Option<usize> {
        self.hover.place
    }

    /// What the hover popup says, while there is one.
    pub fn hover_text(&self) -> Option<&SharedString> {
        self.hover.text.as_ref()
    }

    /// Shows `text` by `place`, if hover is still wanted for that place; returns whether it
    /// is. Lines between lines that start with three backticks are shown as code, and
    /// those lines themselves are not shown. A second answer for the same place is added
    /// under the first.
    pub fn show_hover(&mut self, place: usize, text: &str, cx: &mut Context<Self>) -> bool {
        if self.hover.place != Some(place) || self.hover.own || text.trim().is_empty() {
            return false;
        }
        let text = match &self.hover.text {
            Some(shown) => format!("{shown}\n\n{}", text.trim()),
            None => text.trim().to_owned(),
        };
        self.hover.text = Some(text.into());
        cx.notify();
        true
    }

    /// Takes the hover popup away, and forgets what was asked: an answer still on its way
    /// is not shown.
    pub(crate) fn hide_hover(&mut self, cx: &mut Context<Self>) {
        let hover = &mut self.hover;
        (hover.rest, hover.own) = (None, false);
        hover.scroll = ScrollHandle::new();
        if hover.place.take().is_some() | hover.text.take().is_some() {
            cx.notify();
        }
    }

    /// Whether Escape has a popup to close, or a question to take back.
    pub(crate) fn has_hover(&self) -> bool {
        self.hover.place.is_some()
    }

    /// The popup, just above the line of the place it is about, or below it if the editor has
    /// no room above.
    pub(crate) fn render_hover(
        &self,
        window: &mut Window,
        cx: &Context<Self>,
    ) -> Option<AnyElement> {
        let (place, text) = (self.hover.place?, self.hover.text.as_ref()?);
        // By the start of the word, not the letter the pointer is on: the pointer gets to
        // the popup straight from any of them.
        let place = match &self.hover.target {
            Some(Target::Word(word)) if word.contains(&place) => word.start,
            _ => place,
        };
        let place = self
            .buffer
            .offset_to_point(self.buffer.clip_offset(place))
            .ok()?;
        let line_text = self.buffer.line_text(place.line).ok()?;
        let measure = self.measure_line(place.line, &line_text, self.char_width, window, cx);
        let x = measure.x(place.column);
        let place = self.line_place(place.line, x, Side::Above);

        let colors = xm_theme::colors(cx);
        let mut code = false;
        let mut lines = Vec::new();
        for line in text.lines() {
            if line.trim_start().starts_with("```") {
                code = !code;
                continue;
            }
            if lines.len() == MAX_LINES {
                lines.push(div().child("…"));
                break;
            }
            // An empty line still takes its height.
            let shown: SharedString = if line.is_empty() {
                " ".into()
            } else {
                line.to_owned().into()
            };
            let row = div().child(shown);
            lines.push(match code {
                true => row.font_family(FONT_FAMILY).whitespace_nowrap(),
                false => row,
            });
        }
        // The lines have the height they need, and the popup scrolls what does not fit: a
        // limit on the box they are laid out in would squeeze them.
        let lines = div()
            .debug_selector(|| "hover-lines".into())
            .px_2()
            .py_1()
            .flex()
            .flex_col()
            .children(lines);
        let room = place.max_height(window.viewport_size().height);
        let popup = div()
            .id("hover-popup")
            .debug_selector(|| "hover-popup".into())
            .occlude()
            .max_w(px(560.0))
            .max_h(room.min(MAX_HEIGHT))
            .overflow_x_hidden()
            .overflow_y_scroll()
            .track_scroll(&self.hover.scroll)
            .rounded_md()
            .border_1()
            .border_color(colors.elevated_border)
            .bg(colors.elevated_background)
            .text_color(colors.text)
            .shadow_md()
            .child(lines);
        let popup = beside_line(place, popup.into_any_element());
        Some(deferred(popup).with_priority(1).into_any_element())
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::rc::Rc;

    use gpui::{
        Entity, Modifiers, ScrollDelta, ScrollWheelEvent, TestAppContext, VisualTestContext, point,
        size,
    };

    use super::*;
    use crate::editor::tests::open_editor;

    /// The point of the window `cells` cells into line `line` of the editor.
    fn at(
        line: usize,
        cells: f32,
        editor: &Entity<Editor>,
        cx: &mut VisualTestContext,
    ) -> gpui::Point<Pixels> {
        editor.read_with(cx, |editor, _| {
            let down = LINE_HEIGHT * (line as f32 + 0.5);
            editor.text_origin + point(editor.char_width * cells, down)
        })
    }

    #[gpui::test]
    fn the_popup_is_beside_its_line_and_inside_the_window(cx: &mut TestAppContext) {
        let (editor, cx) = open_editor(&"a word\n".repeat(40), cx);
        let window = size(px(700.0), px(500.0));
        cx.simulate_resize(window);
        // The popup about the second word of a line, and the top of that line.
        let shown = |line: usize, text: &str, cx: &mut VisualTestContext| {
            editor.update(cx, |editor, cx| {
                let place = line * "a word\n".len() + 2;
                editor.ask_hover(place, cx);
                assert!(editor.show_hover(place, text, cx));
            });
            cx.run_until_parked();
            let top = at(line, 0.0, &editor, cx).y - LINE_HEIGHT * 0.5;
            (cx.debug_bounds("hover-popup").unwrap(), top)
        };

        // Above, where there is room; below the first lines.
        let (popup, line) = shown(10, "one\ntwo", cx);
        assert_eq!(popup.bottom(), line);
        for first in [0, 1] {
            let (popup, line) = shown(first, "one\ntwo", cx);
            assert_eq!(popup.top(), line + LINE_HEIGHT);
        }
        // However much it says, and however wide, it stays in the window, off the line.
        let long = "many words that go on ".repeat(20);
        let long = [long.as_str(); 30].join("\n");
        for at in [0, 5, 12, 20] {
            let (popup, line) = shown(at, &long, cx);
            assert!(popup.bottom() <= line || popup.top() >= line + LINE_HEIGHT);
            assert!(popup.top() >= px(0.0) && popup.bottom() <= window.height);
            assert!(popup.left() >= px(0.0) && popup.right() <= window.width);
            assert!(popup.size.height > px(200.0), "{popup:?}");
        }
        // The lines are as tall as they need, in a popup that is not, with any room.
        let lines = cx.debug_bounds("hover-lines").unwrap().size;
        cx.simulate_resize(size(px(700.0), px(20_000.0)));
        let (popup, _) = shown(20, &long, cx);
        assert_eq!(popup.size.height, MAX_HEIGHT);
        assert!(lines.height > MAX_HEIGHT * 2.0);
        assert_eq!(cx.debug_bounds("hover-lines").unwrap().size, lines);
    }

    #[gpui::test]
    fn a_long_answer_is_scrolled_with_the_pointer_on_the_popup(cx: &mut TestAppContext) {
        let (editor, cx) = open_editor(&"first second\n".repeat(60), cx);
        cx.simulate_resize(size(px(700.0), px(500.0)));
        let asked = Rc::new(RefCell::new(0));
        cx.update(|_, cx| {
            let asked = asked.clone();
            cx.subscribe(&editor, move |_, event: &EditorEvent, _| {
                *asked.borrow_mut() += matches!(event, EditorEvent::HoverRequested(_)) as usize;
            })
            .detach();
        });
        let go = |position, cx: &mut VisualTestContext| {
            cx.simulate_mouse_move(position, None, Modifiers::default());
            cx.executor().advance_clock(HOVER_DELAY * 2);
            cx.run_until_parked();
        };
        let wheel = |position, down: f32, cx: &mut VisualTestContext| {
            cx.simulate_event(ScrollWheelEvent {
                position,
                delta: ScrollDelta::Pixels(point(px(0.0), px(-down))),
                ..Default::default()
            });
            cx.run_until_parked();
        };
        let shown = |cx: &mut VisualTestContext| {
            editor.read_with(cx, |editor, _| editor.hover_text().is_some())
        };
        let text_scroll = |cx: &mut VisualTestContext| editor.read_with(cx, |it, _| it.scroll.y);

        // Resting on the last letter of the second word; the popup starts by the first.
        let word = at(3, 11.5, &editor, cx);
        go(word, cx);
        let place = editor.read_with(cx, |editor, _| editor.hover_place().unwrap());
        let long = ["line"; 100].join("\n");
        editor.update(cx, |editor, cx| {
            assert!(editor.show_hover(place, &long, cx))
        });
        cx.run_until_parked();
        let popup = cx.debug_bounds("hover-popup").unwrap();
        let start = at(3, 6.0, &editor, cx);
        assert!((popup.left() - start.x).abs() <= px(1.0), "{popup:?}");
        let lines = |cx: &mut VisualTestContext| cx.debug_bounds("hover-lines").unwrap();
        let before = lines(cx);
        assert!(before.bottom() > popup.bottom() + px(500.0));

        // On the popup it stays, and nothing is asked about the text behind it.
        let on_popup = popup.origin + point(px(20.0), px(50.0));
        go(on_popup, cx);
        assert!(shown(cx));
        assert_eq!(*asked.borrow(), 1);
        // The wheel moves what it says, not the text, as far as its last line.
        wheel(on_popup, 100.0, cx);
        assert_eq!(lines(cx).top(), before.top() - px(100.0));
        wheel(on_popup, 100_000.0, cx);
        // The last line ends above the padding, which the border may cover a little of.
        let last = lines(cx).bottom() - px(4.0);
        assert!(last < popup.bottom() && last > popup.bottom() - px(8.0));
        assert_eq!(cx.debug_bounds("hover-popup"), Some(popup));
        assert_eq!(text_scroll(cx), 0.0);

        // Off it, it goes; the next one starts at its first line.
        go(at(1, 30.0, &editor, cx), cx);
        assert!(!shown(cx));
        go(word, cx);
        editor.update(cx, |editor, cx| {
            assert!(editor.show_hover(place, &long, cx))
        });
        cx.run_until_parked();
        assert_eq!(lines(cx), before);
        // Over the text the wheel scrolls the text, and the popup goes.
        wheel(word, 40.0, cx);
        assert!(!shown(cx));
        assert_eq!(text_scroll(cx), 40.0);
    }

    #[gpui::test]
    fn resting_on_a_word_asks_about_it_and_leaving_takes_the_answer_away(cx: &mut TestAppContext) {
        let (editor, cx) = open_editor("let value = 1;\n\nnext line", cx);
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
        let rest = |line: usize, cells: f32, time: Duration, cx: &mut VisualTestContext| {
            let position = at(line, cells, &editor, cx);
            cx.simulate_mouse_move(position, None, Modifiers::default());
            cx.executor().advance_clock(time);
            cx.run_until_parked();
        };
        let place =
            |cx: &mut VisualTestContext| editor.read_with(cx, |editor, _| editor.hover_place());
        let text = |cx: &mut VisualTestContext| {
            editor.read_with(cx, |editor, _| editor.hover_text().map(ToString::to_string))
        };
        let answer = |place: usize, text: &str, cx: &mut VisualTestContext| {
            let shown = editor.update(cx, |editor, cx| editor.show_hover(place, text, cx));
            cx.run_until_parked();
            shown
        };

        // Not at once, and moving inside the word does not start the wait again.
        rest(0, 5.5, HOVER_DELAY / 2, cx);
        assert!(asked.borrow().is_empty());
        rest(0, 7.5, HOVER_DELAY / 2 + Duration::from_millis(10), cx);
        assert_eq!((asked.borrow().clone(), place(cx)), (vec![5], Some(5)));
        // The answer for that place is shown, with its code; one for another place is not.
        assert!(!answer(9, "about something else", cx));
        assert!(answer(5, "the value\n```rust\nlet value: i32\n```", cx));
        assert!(answer(5, "and more", cx));
        let shown = "the value\n```rust\nlet value: i32\n```\n\nand more";
        assert_eq!(text(cx).as_deref(), Some(shown));
        rest(0, 4.5, HOVER_DELAY * 2, cx);
        assert_eq!((asked.borrow().len(), text(cx).is_some()), (1, true));

        // Off the word it goes, and an answer that comes now is too late.
        rest(1, 3.0, HOVER_DELAY * 2, cx);
        assert_eq!((place(cx), text(cx)), (None, None));
        assert!(!answer(5, "late", cx));
        // Nothing is asked about no word: an empty line, past the end of one, a space.
        rest(0, 30.0, HOVER_DELAY * 2, cx);
        rest(0, 3.5, HOVER_DELAY * 2, cx);
        rest(9, 1.0, HOVER_DELAY * 2, cx);
        assert_eq!(asked.borrow().len(), 1);
        // Another word is another question.
        rest(2, 6.5, HOVER_DELAY * 2, cx);
        assert_eq!((asked.borrow().clone(), place(cx)), (vec![5, 22], Some(22)));
        assert!(answer(22, "a line", cx));

        // A click moves the cursor, which takes it away; the key asks where the cursor is.
        let position = at(2, 1.0, &editor, cx);
        cx.simulate_click(position, Modifiers::default());
        assert_eq!((place(cx), text(cx)), (None, None));
        cx.simulate_keystrokes("cmd-k cmd-i");
        assert_eq!(
            (asked.borrow().clone(), place(cx)),
            (vec![5, 22, 17], Some(17))
        );
        assert!(answer(17, "next", cx));
        // Escape closes it, and so does typing.
        cx.simulate_keystrokes("escape");
        assert_eq!((place(cx), text(cx)), (None, None));
        cx.simulate_keystrokes("cmd-k cmd-i");
        assert!(answer(17, "next", cx));
        cx.simulate_input("x");
        assert_eq!((place(cx), text(cx)), (None, None));
        assert_eq!(
            editor.read_with(cx, |editor, _| editor.buffer().text()),
            "let value = 1;\n\nnxext line"
        );
    }
}
