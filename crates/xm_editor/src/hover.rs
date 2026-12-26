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
//! An answer is plain text or Markdown, which `xm_markdown` draws. A click on a link of it
//! to the web opens it.
//!
//! What the decorations of the text say about themselves (see `decorations`) is shown the
//! same way, and that the editor does know: the hover of a styled range is added to the
//! answers for a word in it, and the hover of a text drawn after or inside a line is shown
//! when the pointer rests on that text, with nothing asked.

use std::ops::Range;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use gpui::{
    AnyElement, AnyView, App, ClickEvent, Context, Div, MouseMoveEvent, Pixels, ScrollHandle,
    SharedString, Subscription, Task, Window, deferred, div, prelude::*, px,
};
use xm_markdown::{CodeHighlighter, Look, Markdown, Shown, is_for_the_system, link_tooltip};
use xm_text::Selection;

use crate::decorations::{DecorationClicked, DecorationOwner};
use crate::editor::{Editor, EditorEvent};
use crate::measure::LineMeasure;
use crate::popup::{Side, beside_line};
use crate::settings::{FONT_SIZE, LINE_HEIGHT};

/// How long the pointer rests on a word before hover is asked for.
pub const HOVER_DELAY: Duration = Duration::from_millis(400);

/// The tallest the popup is, even with more room. What does not fit is scrolled.
const MAX_HEIGHT: Pixels = px(400.0);

/// The room under the line that is enough for a popup with a view: some eight rows.
const ROOM_FOR_VIEW: Pixels = px(200.0);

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
    pub(crate) hover: Option<SharedString>,
    action: Option<SharedString>,
}

/// Something that was said about a place.
struct Answer {
    text: String,
    /// The text, read, if it is Markdown.
    markdown: Option<Markdown>,
    /// What is drawn instead of the text, if whoever answered draws it.
    view: Option<AnyView>,
}

/// Where an editor is with hover.
#[derive(Default)]
pub(crate) struct Hover {
    /// What the pointer is on, if it is on a word or on a drawn text.
    target: Option<Target>,
    /// What the pointer is on is a drawn text that can be clicked.
    clickable: bool,
    /// What is shown is a drawn text's own hover: nobody was asked, and no answer is taken.
    own: bool,
    /// Runs while the pointer rests on that word, until hover is asked for.
    rest: Option<Task<()>>,
    /// The place hover was asked for and not yet dismissed.
    place: Option<usize>,
    /// What is shown for that place, one under the other, once it is known.
    answers: Vec<Answer>,
    /// Colours the code in the answers again when more is known of its languages. There from
    /// the first answer that is Markdown.
    _code_colours: Option<Subscription>,
    /// The link to the web under the pointer.
    link: Option<Arc<str>>,
    /// How far the popup is scrolled, and where it was last drawn.
    scroll: ScrollHandle,
}

impl Editor {
    /// Whether a point of the window is on the hover popup.
    pub(crate) fn on_hover_popup(&self, position: gpui::Point<Pixels>) -> bool {
        !self.hover.answers.is_empty() && self.hover.scroll.bounds().contains(&position)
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
        let row = (y / f32::from(self.options.line_height)).floor();
        if x < px(0.0) || row < 0.0 || row as usize >= self.rows.row_count() {
            return None;
        }
        // A row that is not of the text has no word.
        let no_text = self.rows.is_extra(row as usize) && self.rest_in_row(row as usize).is_none();
        if no_text
            || self.rows.is_below(row as usize)
            || self.is_on_suggestion(position, window, cx)
        {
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
    pub(crate) fn drawn_text_under(
        &self,
        position: gpui::Point<Pixels>,
        window: &Window,
        cx: &App,
    ) -> Option<DrawnText> {
        let x = position.x - self.text_origin.x + px(self.scroll.x);
        let y = f32::from(position.y - self.text_origin.y) + self.scroll.y;
        let row = (y / f32::from(self.options.line_height)).floor();
        if x < px(0.0) || row < 0.0 || row as usize >= self.rows.row_count() {
            return None;
        }
        let (line, row) = self.rows.line_at(row as usize);
        if line >= self.buffer.line_count() {
            return None;
        }
        let decorations = &self.document().read(cx).decorations;
        if decorations.is_empty() {
            return None;
        }
        let text = self.buffer.line_text(line).ok()?;
        let start = self.buffer.point_to_offset(xm_text::Point::new(line, 0));
        let start = start.ok()?;
        // In the row before the line: the texts above it, as `render` lays them out.
        let above = (y / f32::from(self.options.line_height)).floor() as usize;
        let rest = self.rest_in_row(above);
        if self.rows.is_gap(above) || (self.rows.inserted_at(above).is_some() && rest.is_none()) {
            return None;
        }
        if self.rows.is_above(above) {
            let tab_size = self.options.tab_size;
            let gap = crate::editor::ABOVE_SEPARATOR.chars().count();
            let mut left = self.char_width * crate::editor::indent_cells(&text, tab_size) as f32;
            for (owner, above) in decorations.above(line) {
                let width =
                    LineMeasure::new(&above.text, self.char_width, &self.options, window).width();
                if (left..left + width).contains(&x) {
                    return Some(DrawnText {
                        target: Target::Drawn {
                            owner: owner.clone(),
                            inline: true,
                            place: start,
                        },
                        hover: None,
                        action: above.action.clone(),
                    });
                }
                left += width + self.char_width * gap as f32;
            }
            return None;
        }
        let measure = self.measure_line(line, &text, self.char_width, window, cx);
        // Across the line, as the measure is, not across the row the point is in; past the
        // end of a row that is not the line's last there is nothing.
        let breaks = match self.rows.rows_of(line) > 1 {
            true => self.breaks_of(line, &text),
            false => Vec::new(),
        };
        // What is after the cursor can be at the end of a suggestion: a line by itself.
        let from = self.rest_from(line).map(|from| start + from);
        let (measure, breaks, len, row) = match rest.zip(measure.rest()) {
            Some(((rest, row), measure)) => (measure, &rest.breaks, rest.text.len(), row),
            None => (&measure, &breaks, text.len(), row),
        };
        let columns = crate::wrap::columns_of_row(breaks, len, row);
        let last = row >= breaks.len() && rest.is_some() == from.is_some();
        let (across, x) = (x, x + measure.x(columns.start));
        // The row after the line has only what is after it, from its start.
        let below = self.rows.is_below(above);
        if !last && x >= measure.x(columns.end) {
            return None;
        }
        let inline = decorations.inline_owned_in(start, text.len()).into_iter();
        let here = |offset: usize| from.is_none_or(|from| (offset >= from) == rest.is_some());
        let inline = inline.filter(|(_, inline)| here(inline.offset));
        let mut inline = inline.zip(measure.inset_spans());
        if let Some(((owner, inline), _)) = inline.find(|(_, span)| !below && span.contains(&x)) {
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
        // After the line, each behind its gap: as `render` lays them out, on its last row.
        if !last {
            return None;
        }
        let (x, mut left) = match below {
            true => (across, px(0.0)),
            false if self.rows.has_below(line) => return None,
            false => (x, measure.width()),
        };
        for (owner, after) in self.texts_after(decorations, line) {
            left += self.char_width * crate::editor::LINE_TEXT_GAP as f32;
            let width =
                LineMeasure::new(&after.text, self.char_width, &self.options, window).width();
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
        // Such a text, and the pointer over it, are drawn another way.
        let clickable = drawn.as_ref().is_some_and(|drawn| drawn.action.is_some());
        let another = target != self.hover.target;
        if clickable != self.hover.clickable || (clickable && another) {
            self.hover.clickable = clickable;
            cx.notify();
        }
        if !another {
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
                    (editor.hover.rest, editor.hover.place) = (None, Some(place));
                    editor.add_answer(&text, false, cx);
                    editor.hover.own = true;
                }
                (None, Some((_, offset))) => editor.ask_hover(offset, cx),
                (None, None) => {}
            });
        }));
    }

    /// Whether the pointer is on a text a feature drew that can be clicked.
    pub(crate) fn on_clickable(&self) -> bool {
        self.hover.clickable
    }

    /// Whether the pointer is on the clickable text `owner` drew inside a line at `place`.
    pub(crate) fn on_clickable_inside(&self, owner: &DecorationOwner, place: usize) -> bool {
        let here = Target::Drawn {
            owner: owner.clone(),
            inline: true,
            place,
        };
        self.hover.clickable && self.hover.target.as_ref() == Some(&here)
    }

    /// Asks whoever listens what there is to say about `place`.
    fn ask_hover(&mut self, place: usize, cx: &mut Context<Self>) {
        self.hover.rest = None;
        self.hover.place = Some(place);
        self.hover.answers.clear();
        self.hover.link = None;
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
    pub fn ask_hover_at_cursor(&mut self, cx: &mut Context<Self>) {
        self.ask_hover(self.selection().head(), cx);
    }

    /// The place hover is wanted for now: asked for, and not dismissed since.
    pub fn hover_place(&self) -> Option<usize> {
        self.hover.place
    }

    /// What the hover popup says, as it was given, while there is one.
    pub fn hover_text(&self) -> Option<String> {
        let answers = self.hover.answers.iter();
        let texts: Vec<_> = answers.map(|answer| answer.text.as_str()).collect();
        (!texts.is_empty()).then(|| texts.join("\n\n"))
    }

    /// Shows `text` by `place`, if hover is still wanted for that place; returns whether it
    /// is. Lines between lines that start with three backticks are shown as code, and
    /// those lines themselves are not shown. A second answer for the same place is added
    /// under the first.
    pub fn show_hover(&mut self, place: usize, text: &str, cx: &mut Context<Self>) -> bool {
        self.hover.place == Some(place) && !self.hover.own && self.add_answer(text, false, cx)
    }

    /// Like [`Self::show_hover`], with a text that is Markdown.
    pub fn show_hover_markdown(
        &mut self,
        place: usize,
        text: &str,
        cx: &mut Context<Self>,
    ) -> bool {
        self.hover.place == Some(place) && !self.hover.own && self.add_answer(text, true, cx)
    }

    /// Like [`Self::show_hover`], with a `view` that is drawn over the other answers;
    /// `text` is what it says. For what changes while it is shown.
    pub fn show_hover_view(
        &mut self,
        place: usize,
        text: &str,
        view: AnyView,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.hover.place != Some(place) || self.hover.own {
            return false;
        }
        let answer = Answer {
            text: text.to_owned(),
            markdown: None,
            view: Some(view),
        };
        // Asked twice for the same place, it can be answered twice.
        self.hover.answers.retain(|answer| answer.view.is_none());
        self.hover.answers.insert(0, answer);
        cx.notify();
        true
    }

    /// Takes the views away from the hover popup, which stays if it has something else.
    pub fn remove_hover_views(&mut self, cx: &mut Context<Self>) {
        self.hover.answers.retain(|answer| answer.view.is_none());
        cx.notify();
    }

    /// Shows one more answer, unless it is empty. Returns whether it does.
    fn add_answer(&mut self, text: &str, markdown: bool, cx: &mut Context<Self>) -> bool {
        let text = text.trim();
        if text.is_empty() {
            return false;
        }
        let text = match text.match_indices('\n').nth(MAX_LINES - 1) {
            Some((end, _)) => format!("{}\n…", &text[..end]),
            None => text.to_owned(),
        };
        if markdown && self.hover._code_colours.is_none() {
            let again = cx.observe_global::<CodeHighlighter>(|editor, cx| {
                let answers = editor.hover.answers.iter_mut();
                for text in answers.filter_map(|answer| answer.markdown.as_mut()) {
                    if text.highlight_again(cx) {
                        cx.notify();
                    }
                }
            });
            self.hover._code_colours = Some(again);
        }
        let markdown = markdown.then(|| Markdown::new(&text, cx));
        let view = None;
        self.hover.answers.push(Answer {
            text,
            markdown,
            view,
        });
        cx.notify();
        true
    }

    /// Takes the hover popup away, and forgets what was asked: an answer still on its way
    /// is not shown.
    pub(crate) fn hide_hover(&mut self, cx: &mut Context<Self>) {
        let hover = &mut self.hover;
        (hover.rest, hover.own, hover.link) = (None, false, None);
        hover.scroll = ScrollHandle::new();
        hover.answers.clear();
        if hover.place.take().is_some() {
            cx.notify();
        }
    }

    pub(crate) fn shows_hover(&self) -> bool {
        !self.hover.answers.is_empty()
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
        let place = self
            .hover
            .place
            .filter(|_| !self.hover.answers.is_empty())?;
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
        let (row, x) = self.char_place(place.line, place.column, &line_text, &measure);
        // A view can grow under the pointer: it does so downwards, and the popup does not
        // go to another side then.
        let side = match self
            .hover
            .answers
            .iter()
            .any(|answer| answer.view.is_some())
        {
            true => Side::Kept(ROOM_FOR_VIEW),
            false => Side::Above,
        };
        let place = self.line_place(row, x, side);

        let colors = xm_theme::colors(cx);
        let font = window.text_style().font();
        let look = Look {
            font: &font,
            code_font: self.options.font_family.clone(),
            size: FONT_SIZE,
            colors: &colors,
        };
        let mut shown = Vec::new();
        let mut lines = Vec::new();
        for answer in &self.hover.answers {
            if !lines.is_empty() {
                lines.push(div().h(LINE_HEIGHT));
            }
            if let Some(view) = &answer.view {
                lines.push(div().child(view.clone()));
                continue;
            }
            match &answer.markdown {
                Some(markdown) => {
                    let (blocks, places) = markdown.draw(None, &look);
                    shown.push(places);
                    // Not the fixed height of a line of code: headings are larger.
                    let blocks = div().flex().flex_col().children(blocks);
                    lines.push(blocks.line_height(window.text_style().line_height));
                }
                None => lines.extend(plain_lines(&answer.text, &self.options.font_family)),
            }
        }
        let shown = Rc::new(shown);
        let moved = shown.clone();
        // The lines have the height they need, and the popup scrolls what does not fit: a
        // limit on the box they are laid out in would squeeze them.
        let lines = div()
            .debug_selector(|| "hover-lines".into())
            .px(px(12.0))
            .py(px(8.0))
            .flex()
            .flex_col()
            .children(lines);
        let room = place.max_height(window.viewport_size().height);
        let popup = xm_theme::popup(cx)
            .id("hover-popup")
            // Not the size of the code, which can be very large.
            .text_size(FONT_SIZE)
            .line_height(LINE_HEIGHT)
            .debug_selector(|| "hover-popup".into())
            .occlude()
            .max_w(px(560.0))
            .max_h(room.min(MAX_HEIGHT))
            .overflow_x_hidden()
            .overflow_y_scroll()
            .track_scroll(&self.hover.scroll)
            .when_some(self.hover.link.clone(), |this, link| {
                this.cursor_pointer().tooltip(link_tooltip(link))
            })
            .on_mouse_move(cx.listener(move |editor, event: &MouseMoveEvent, _, cx| {
                let link = web_link_at(&moved, event.position);
                if editor.hover.link != link {
                    editor.hover.link = link;
                    cx.notify();
                }
            }))
            .on_click(cx.listener(move |_, event: &ClickEvent, _, cx| {
                let ClickEvent::Mouse(event) = event else {
                    return;
                };
                let pressed = web_link_at(&shown, event.down.position);
                let released = web_link_at(&shown, event.up.position);
                if let Some(link) = released.filter(|link| pressed.as_ref() == Some(link)) {
                    cx.open_url(&link);
                }
            }))
            .child(lines);
        let popup = beside_line(place, popup.into_any_element());
        Some(deferred(popup).with_priority(1).into_any_element())
    }
}

/// The link at a point of the window, if it is one a click opens.
fn web_link_at(shown: &[Shown], position: gpui::Point<Pixels>) -> Option<Arc<str>> {
    let link = shown.iter().find_map(|shown| shown.link_at(position));
    link.filter(|link| is_for_the_system(link))
}

/// The lines of a plain text. Those between lines that start with three backticks are code.
pub(crate) fn plain_lines(text: &str, code_font: &SharedString) -> Vec<Div> {
    let mut code = false;
    let mut lines = Vec::new();
    for line in text.lines() {
        if line.trim_start().starts_with("```") {
            code = !code;
            continue;
        }
        // An empty line still takes its height.
        let shown: SharedString = if line.is_empty() {
            " ".into()
        } else {
            line.to_owned().into()
        };
        let row = div().child(shown);
        lines.push(match code {
            true => row.font_family(code_font.clone()).whitespace_nowrap(),
            false => row,
        });
    }
    lines
}

#[cfg(test)]
mod tests {
    use std::cell::{Cell, RefCell};
    use std::rc::Rc;

    use gpui::{
        Entity, Modifiers, ScrollDelta, ScrollWheelEvent, TestAppContext, VisualTestContext, point,
        size,
    };

    use xm_text::{HighlightSpan, SyntaxKind};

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
    fn a_view_is_over_the_answers_and_can_be_taken_away(cx: &mut TestAppContext) {
        let (editor, cx) = open_editor("a word", cx);
        editor.update(cx, |editor, cx| {
            let view = |cx: &mut Context<Editor>| AnyView::from(cx.new(|_| gpui::Empty));
            let shown = view(cx);
            assert!(!editor.show_hover_view(2, "word = 1", shown, cx));
            editor.ask_hover(2, cx);
            assert!(editor.show_hover(2, "a noun", cx));
            let (late, shown) = (view(cx), view(cx));
            assert!(!editor.show_hover_view(0, "a = 1", late, cx));
            assert!(editor.show_hover_view(2, "word = 1", shown, cx));
            let again = view(cx);
            assert!(editor.show_hover_view(2, "word = 1", again, cx));
            assert_eq!(editor.hover_text().unwrap(), "word = 1\n\na noun");
            editor.remove_hover_views(cx);
            assert_eq!(editor.hover_text().unwrap(), "a noun");
        });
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
    fn markdown_is_drawn_and_its_web_links_open(cx: &mut TestAppContext) {
        let (editor, cx) = open_editor("a word", cx);
        // Shows one answer, and gives how tall it is and a point of its first word.
        let shown = |text: &str, markdown: bool, cx: &mut VisualTestContext| {
            editor.update(cx, |editor, cx| {
                editor.ask_hover(2, cx);
                assert!(match markdown {
                    true => editor.show_hover_markdown(2, text, cx),
                    false => editor.show_hover(2, text, cx),
                });
            });
            cx.run_until_parked();
            let lines = cx.debug_bounds("hover-lines").unwrap();
            (lines.size.height, lines.origin + point(px(12.0), px(12.0)))
        };
        // Plain text is as it is written, whatever is in it.
        let (line, _) = shown("# word", false, cx);
        let (heading, _) = shown("# word", true, cx);
        assert!(heading > line, "{heading:?} {line:?}");
        let (_, word) = shown("[word](https://example.com/a)", false, cx);
        cx.simulate_click(word, Modifiers::default());
        assert_eq!(cx.opened_url(), None);
        // A link to something else than the web does nothing.
        for (link, opened) in [
            ("[word](main.rs)", None),
            ("[word](file:///bin/ls)", None),
            (
                "[word](https://example.com/a)",
                Some("https://example.com/a"),
            ),
        ] {
            let (_, word) = shown(link, true, cx);
            cx.simulate_click(word, Modifiers::default());
            assert_eq!(cx.opened_url().as_deref(), opened, "{link}");
            assert!(editor.read_with(cx, |editor, _| editor.hover_text().is_some()));
        }

        // Under what was said before, and no answer for another place.
        let text = editor.update(cx, |editor, cx| {
            editor.ask_hover(2, cx);
            assert!(editor.show_hover(2, "an *error*", cx));
            assert!(editor.show_hover_markdown(2, " *word*\n", cx));
            assert!(!editor.show_hover_markdown(0, "late", cx));
            assert!(!editor.show_hover_markdown(2, "\n", cx));
            editor.hover_text()
        });
        assert_eq!(text.as_deref(), Some("an *error*\n\n*word*"));
    }

    #[gpui::test]
    fn code_in_an_answer_is_coloured_when_its_language_becomes_known(cx: &mut TestAppContext) {
        let (editor, cx) = open_editor("a word", cx);
        let source = "```late\nfn\n```";
        let answers = |cx: &mut VisualTestContext| {
            editor.read_with(cx, |editor, _| {
                let answers = editor.hover.answers.iter();
                answers.map(|it| it.markdown.clone()).collect::<Vec<_>>()
            })
        };
        // The one before has no code: it stays as it is.
        editor.update(cx, |editor, cx| {
            editor.ask_hover(2, cx);
            assert!(editor.show_hover(2, "plain", cx));
            assert!(editor.show_hover_markdown(2, source, cx));
            assert!(editor.show_hover_markdown(2, "*said*", cx));
        });
        cx.run_until_parked();
        let before = answers(cx);
        let draws = Rc::new(Cell::new(0));
        let seen = draws.clone();
        let watching = cx.update(|_, cx| cx.observe(&editor, move |_, _| seen.set(seen.get() + 1)));
        let know = |cx: &mut VisualTestContext| {
            cx.update(|_, cx| {
                cx.set_global(CodeHighlighter(|_, _| {
                    Some(Arc::new(|code| {
                        vec![HighlightSpan::new(0..code.len(), SyntaxKind::Keyword)]
                    }))
                }));
            });
            cx.run_until_parked();
        };
        know(cx);
        let after = answers(cx);
        let same: Vec<_> = before.iter().zip(&after).map(|(a, b)| a == b).collect();
        assert_eq!((same, draws.get()), (vec![true, false, true], 1));
        // Nothing new: not drawn again.
        know(cx);
        assert_eq!(draws.get(), 1);
        drop(watching);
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
        let text =
            |cx: &mut VisualTestContext| editor.read_with(cx, |editor, _| editor.hover_text());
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
