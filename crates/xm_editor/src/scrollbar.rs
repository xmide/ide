//! The scroll bar: a thin column at the right of the text that shows which part of it is
//! in sight, and where in the whole of it things are.
//!
//! It counts rows, as the editor draws them: a wrapped line as many as it has, a line
//! that is folded away none. Its *thumb* is as high, of the bar, as what is in sight is of
//! all there is to scroll through, and is dragged to scroll; a click beside it brings it
//! there. Since the last row can be scrolled up to the top of the editor, there is that
//! much to scroll through after the text.
//!
//! *Marks* show where things are: what is underlined (the problems of the file), at the
//! right of the bar in the colour of the underline, and the matches of Find at its left.
//! They are painted, not laid out, however many there are.
//!
//! The bar has a width of its own beside the text, so it never covers any of it. It is
//! faint until the pointer is over the editor or the text is scrolled.

use std::time::Duration;

use gpui::{
    Bounds, Context, DispatchPhase, Hsla, MouseButton, MouseDownEvent, MouseMoveEvent,
    MouseUpEvent, Pixels, Stateful, Window, canvas, div, fill, point, prelude::*, px, size,
};

use crate::editor::Editor;

/// How wide the bar is.
pub(crate) const BAR_WIDTH: Pixels = px(12.0);
/// The thumb is never shorter, however long the text.
const MIN_THUMB: f32 = 24.0;
/// How high a mark is.
const MARK_HEIGHT: f32 = 2.0;
/// How long the bar stays plain after the text was scrolled.
const SHOWN_FOR: Duration = Duration::from_millis(1200);
/// The group of the editor, for what shows while the pointer is over it.
pub(crate) const EDITOR_GROUP: &str = "editor";

/// What the bar is worked out from, all in pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Bar {
    /// How far the text can be scrolled.
    pub max_scroll: f32,
    /// How high what is in sight of the text is.
    pub viewport: f32,
    /// How high the bar is.
    pub track: f32,
}

impl Bar {
    /// All there is to scroll through.
    fn content(&self) -> f32 {
        self.max_scroll + self.viewport
    }

    /// How high the thumb is. `None` if there is nothing to scroll.
    pub fn thumb_height(&self) -> Option<f32> {
        if self.max_scroll <= 0.0 || self.viewport <= 0.0 || self.track <= 0.0 {
            return None;
        }
        let height = self.viewport / self.content() * self.track;
        Some(height.max(MIN_THUMB).min(self.track))
    }

    /// Where the thumb begins when the text is scrolled by `scroll`.
    pub fn thumb_top(&self, scroll: f32) -> Option<f32> {
        let room = self.track - self.thumb_height()?;
        Some((scroll / self.max_scroll).clamp(0.0, 1.0) * room)
    }

    /// How far the text is scrolled when the thumb begins at `top`.
    pub fn scroll_at(&self, top: f32) -> f32 {
        let Some(height) = self.thumb_height() else {
            return 0.0;
        };
        let room = self.track - height;
        match room > 0.0 {
            true => (top / room).clamp(0.0, 1.0) * self.max_scroll,
            false => 0.0,
        }
    }

    /// Where on the bar the row that is `above` pixels from the start of the text is
    /// marked: where the thumb begins when that row is at the top.
    pub fn mark_at(&self, above: f32) -> f32 {
        match self.content() > 0.0 {
            true => (above / self.content() * self.track).min(self.track - MARK_HEIGHT),
            false => 0.0,
        }
    }
}

/// What was last drawn of the bar, for the tests: the thumb and the marks.
#[cfg(test)]
pub(crate) type DrawnBar = (Option<(f32, f32)>, Vec<Mark>);

/// Something marked on the bar: the row it is at, its colour, and whether it is a match
/// of Find, which is marked at the left, or else at the right.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Mark {
    pub row: usize,
    pub color: Hsla,
    pub is_match: bool,
}

impl Editor {
    /// What is marked on the bar now, in the order of the text: the first row of each
    /// line with something underlined, and of each match of Find while its bar is open.
    pub(crate) fn bar_marks(&self, cx: &gpui::App) -> Vec<Mark> {
        let row_of = |offset: usize| {
            let line = self.buffer.offset_to_point(offset).ok()?.line;
            (self.rows.rows_of(line) > 0).then(|| self.rows.first_row(line))
        };
        let mut marks = Vec::new();
        for underline in self.underlines() {
            if let Some(row) = row_of(underline.range.start) {
                let (color, is_match) = (underline.color, false);
                marks.push(Mark {
                    row,
                    color,
                    is_match,
                });
            }
        }
        let color = xm_theme::colors(cx).accent;
        for found in self.shown_matches() {
            if let Some(row) = row_of(found.start) {
                marks.push(Mark {
                    row,
                    color,
                    is_match: true,
                });
            }
        }
        // One of a kind for a row.
        marks.sort_by_key(|mark| (mark.row, mark.is_match));
        marks.dedup_by_key(|mark| (mark.row, mark.is_match));
        marks
    }

    /// The text was scrolled: the bar is plain for a while.
    pub(crate) fn show_bar(&mut self, cx: &mut Context<Self>) {
        self.bar_shown = Some(cx.spawn(async move |editor, cx| {
            cx.background_executor().timer(SHOWN_FOR).await;
            let _ = editor.update(cx, |editor, cx| {
                editor.bar_shown = None;
                cx.notify();
            });
        }));
    }

    /// The bar as it is now.
    fn bar(&self) -> Bar {
        Bar {
            max_scroll: self.scroll_limits.max_y,
            viewport: f32::from(self.text_area.height),
            track: f32::from(self.text_area.height),
        }
    }

    /// The pointer is pressed on the bar: on the thumb it takes hold of it, beside it the
    /// thumb comes to be around that place first.
    fn press_bar(&mut self, event: &MouseDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        cx.stop_propagation();
        let bar = self.bar();
        let (Some(top), Some(height)) = (bar.thumb_top(self.scroll.y), bar.thumb_height()) else {
            return;
        };
        let at = f32::from(event.position.y - self.bar_track.origin.y);
        let held = match (top..top + height).contains(&at) {
            true => at - top,
            false => height / 2.0,
        };
        self.bar_held = Some(held);
        self.drag_bar(event.position.y, cx);
    }

    /// The thumb is held and the pointer is at `y` of the window: the text is scrolled
    /// to where that puts the thumb.
    fn drag_bar(&mut self, y: Pixels, cx: &mut Context<Self>) {
        let Some(held) = self.bar_held else {
            return;
        };
        let top = f32::from(y - self.bar_track.origin.y) - held;
        let scroll = self.bar().scroll_at(top);
        if scroll != self.scroll.y {
            self.scroll.y = scroll;
            self.hide_hover(cx);
            self.hide_completions(cx);
            cx.notify();
        }
    }

    /// The bar, as high as the editor.
    pub(crate) fn render_scrollbar(&mut self, cx: &mut Context<Self>) -> Stateful<gpui::Div> {
        let colors = xm_theme::colors(cx);
        let bar = self.bar();
        let thumb = bar.thumb_top(self.scroll.y).zip(bar.thumb_height());
        let marks = self.bar_marks(cx);
        #[cfg(test)]
        {
            *self.drawn_bar.borrow_mut() = (thumb, marks.clone());
        }
        let line_height = f32::from(self.options.line_height);
        let editor = cx.entity();
        let held = self.bar_held.is_some().then(|| cx.entity());
        let painted = canvas(
            move |bounds, _, cx| {
                // Where it is, for the pointer. It is as high as the text beside it.
                editor.update(cx, |editor, cx| {
                    // The first time, the editor was drawn before it had a size: again.
                    if editor.bar_track.size.height <= px(0.0) && bounds.size.height > px(0.0) {
                        let id = cx.entity_id();
                        cx.defer(move |cx| cx.notify(id));
                    }
                    editor.bar_track = bounds;
                });
            },
            move |bounds: Bounds<Pixels>, _, window, _| {
                // Several at the same place of the bar are painted once.
                let mut last = (f32::MIN, false);
                for mark in &marks {
                    let y = bar.mark_at(mark.row as f32 * line_height).floor();
                    if (y, mark.is_match) == last {
                        continue;
                    }
                    last = (y, mark.is_match);
                    let (x, width) = match mark.is_match {
                        true => (px(1.0), px(4.0)),
                        false => (px(6.0), px(5.0)),
                    };
                    let origin = bounds.origin + point(x, px(y));
                    let quad = Bounds::new(origin, size(width, px(MARK_HEIGHT)));
                    window.paint_quad(fill(quad, mark.color));
                }
                // While the thumb is held the pointer is followed over the whole window.
                let Some(editor) = held else { return };
                let released = editor.clone();
                window.on_mouse_event(move |event: &MouseMoveEvent, phase, _, cx| {
                    if phase == DispatchPhase::Bubble {
                        editor.update(cx, |editor, cx| editor.drag_bar(event.position.y, cx));
                    }
                });
                window.on_mouse_event(move |event: &MouseUpEvent, phase, _, cx| {
                    if phase == DispatchPhase::Bubble && event.button == MouseButton::Left {
                        released.update(cx, |editor, cx| {
                            editor.bar_held = None;
                            editor.show_bar(cx);
                            cx.notify();
                        });
                    }
                });
            },
        )
        .absolute()
        .size_full();
        // Faint until the pointer is over the editor, or the text is scrolled.
        let plain = self.bar_held.is_some() || self.bar_shown.is_some();
        let (faint, strong) = (
            colors.text_muted.opacity(0.12),
            colors.text_muted.opacity(0.4),
        );
        let thumb = thumb.map(|(top, height)| {
            div()
                .debug_selector(|| "scrollbar-thumb".into())
                .absolute()
                .top(px(top))
                .left(px(2.0))
                .right(px(2.0))
                .h(px(height))
                .rounded_full()
                .bg(if plain { strong } else { faint })
                .group_hover(EDITOR_GROUP, |thumb| thumb.bg(strong))
        });
        div()
            .id("scrollbar")
            .debug_selector(|| "scrollbar".into())
            .flex_none()
            .relative()
            .w(BAR_WIDTH)
            .h_full()
            .cursor_default()
            .on_mouse_down(MouseButton::Left, cx.listener(Self::press_bar))
            .children(thumb)
            .child(painted)
    }
}

#[cfg(test)]
mod tests {
    use gpui::{Modifiers, TestAppContext, VisualTestContext};

    use super::*;
    use crate::editor::tests::open_editor;
    use crate::settings::LINE_HEIGHT;

    #[test]
    fn the_thumb_is_what_is_in_sight_of_all_there_is_to_scroll() {
        // 300 of text in sight, 900 more to scroll: a quarter of the bar.
        let bar = Bar {
            max_scroll: 900.0,
            viewport: 300.0,
            track: 400.0,
        };
        assert_eq!(bar.thumb_height(), Some(100.0));
        assert_eq!(bar.thumb_top(0.0), Some(0.0));
        assert_eq!(bar.thumb_top(450.0), Some(150.0));
        assert_eq!(bar.thumb_top(900.0), Some(300.0));
        assert_eq!(bar.thumb_top(5000.0), Some(300.0));
        // And back: where the thumb is put says how far the text is scrolled.
        assert_eq!(bar.scroll_at(150.0), 450.0);
        assert_eq!((bar.scroll_at(-20.0), bar.scroll_at(999.0)), (0.0, 900.0));
        // A row is marked where the thumb begins when it is at the top.
        assert_eq!(bar.mark_at(450.0), 150.0);
        assert_eq!(bar.mark_at(900.0), 300.0);

        // Never too short to take hold of, and none when all of the text is in sight.
        let long = Bar {
            max_scroll: 1_000_000.0,
            ..bar
        };
        assert_eq!(long.thumb_height(), Some(MIN_THUMB));
        assert_eq!(long.thumb_top(1_000_000.0), Some(400.0 - MIN_THUMB));
        assert_eq!(long.scroll_at(400.0 - MIN_THUMB), 1_000_000.0);
        let short = Bar {
            max_scroll: 0.0,
            ..bar
        };
        assert_eq!((short.thumb_height(), short.thumb_top(0.0)), (None, None));
        assert_eq!(short.scroll_at(100.0), 0.0);
    }

    /// Where the thumb begins and how high it is, and the row of each mark with whether
    /// it is a match of Find.
    type Drawn = (Option<(f32, f32)>, Vec<(usize, bool)>);

    fn drawn(editor: &gpui::Entity<Editor>, cx: &mut VisualTestContext) -> Drawn {
        cx.run_until_parked();
        editor.read_with(cx, |editor, _| {
            let (thumb, marks) = editor.drawn_bar.borrow().clone();
            let marks = marks.iter().map(|mark| (mark.row, mark.is_match));
            (thumb, marks.collect())
        })
    }

    #[gpui::test]
    fn the_bar_scrolls_the_text_and_marks_what_is_underlined_and_found(cx: &mut TestAppContext) {
        let text = "one two\n".repeat(200);
        let (editor, cx) = open_editor(&text, cx);
        cx.run_until_parked();
        let track = cx.debug_bounds("scrollbar").expect("the bar is drawn");
        let (thumb, marks) = drawn(&editor, cx);
        let (top, height) = thumb.expect("there is more text than fits");
        assert_eq!((top, marks.len()), (0.0, 0));
        // It has its own width at the right: the text, and the minimap after it, end
        // where it begins.
        let text_area = editor.read_with(cx, |editor, _| (editor.text_origin, editor.text_area));
        assert_eq!(track.size.width, BAR_WIDTH);
        let map = crate::minimap::MAP_WIDTH;
        assert_eq!(text_area.0.x + text_area.1.width + map, track.origin.x);

        // Dragging the thumb scrolls: to the end of the bar is to the end of the text.
        let x = track.origin.x + BAR_WIDTH / 2.0;
        let scroll = |cx: &mut VisualTestContext| editor.read_with(cx, |editor, _| editor.scroll.y);
        cx.simulate_mouse_down(
            point(x, track.origin.y + px(height / 2.0)),
            MouseButton::Left,
            Modifiers::default(),
        );
        cx.simulate_mouse_move(
            point(x + px(300.0), track.origin.y + px(height / 2.0 + 40.0)),
            MouseButton::Left,
            Modifiers::default(),
        );
        let bar = editor.read_with(cx, |editor, _| editor.bar());
        // To a hundredth of a pixel: the arithmetic is not exact.
        let near = |a: f32, b: f32| assert!((a - b).abs() < 0.01, "{a} is not {b}");
        near(scroll(cx), bar.scroll_at(40.0));
        near(drawn(&editor, cx).0.unwrap().0, 40.0);
        cx.simulate_mouse_move(
            point(x, track.origin.y + track.size.height + px(500.0)),
            MouseButton::Left,
            Modifiers::default(),
        );
        assert_eq!(scroll(cx), f32::from(LINE_HEIGHT) * 200.0);
        cx.simulate_mouse_up(
            point(x, track.origin.y),
            MouseButton::Left,
            Modifiers::default(),
        );
        // Let go, the pointer no longer moves it.
        cx.simulate_mouse_move(point(x, track.origin.y), None, Modifiers::default());
        assert_eq!(scroll(cx), f32::from(LINE_HEIGHT) * 200.0);

        // A click beside the thumb brings it around that place.
        let middle = track.size.height / 2.0;
        cx.simulate_mouse_down(
            point(x, track.origin.y + middle),
            MouseButton::Left,
            Modifiers::default(),
        );
        cx.simulate_mouse_up(
            point(x, track.origin.y + middle),
            MouseButton::Left,
            Modifiers::default(),
        );
        let (top, _) = drawn(&editor, cx).0.unwrap();
        near(top, f32::from(middle) - height / 2.0);

        // What is underlined is marked at its row, once for a row; folded away, not at all.
        let red = gpui::red();
        editor.update(cx, |editor, cx| {
            let at = |line: usize| crate::Underline {
                range: line * 8..line * 8 + 3,
                color: red,
            };
            editor.set_underlines(vec![at(3), at(3), at(50), at(120)], cx);
        });
        assert_eq!(
            drawn(&editor, cx).1,
            [(3, false), (50, false), (120, false)]
        );
        editor.update(cx, |editor, cx| {
            editor.set_fold_blocks(Some(std::iter::once(10..=100).collect()), cx);
            editor.set_selections(xm_text::Selection::cursor(10 * 8).into(), cx);
            editor.fold(cx);
        });
        // Lines 11 to 100 have no row: line 120 is at row 30.
        assert_eq!(drawn(&editor, cx).1, [(3, false), (30, false)]);

        // The matches of Find are marked too while its bar is open, in their own place.
        editor.update(cx, |editor, cx| {
            editor.unfold_all(cx);
            editor.replace_each(vec![(8..11, "six"), (808..811, "six")], cx);
            editor.set_underlines(Vec::new(), cx);
            editor.focus_handle.clone()
        });
        cx.simulate_click(point(px(200.0), px(200.0)), Modifiers::default());
        cx.simulate_keystrokes("cmd-f");
        cx.simulate_input("six");
        assert_eq!(drawn(&editor, cx).1, [(1, true), (101, true)]);
        cx.simulate_keystrokes("escape");
        assert!(drawn(&editor, cx).1.is_empty());
    }
}
