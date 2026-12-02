use gpui::{
    Context, Pixels, ScrollWheelEvent, Size, Window, canvas, div, font, prelude::*, px, size,
};
use xm_text::Buffer;

use crate::display::display_lines;
use crate::scroll::{Scroll, ScrollLimits, visible_rows};
use crate::settings::{FONT_FAMILY, FONT_SIZE, LINE_HEIGHT, TAB_SIZE};

/// Empty space kept to the right of the longest line, in characters, so its end is not glued
/// to the edge when scrolled all the way right.
const RIGHT_MARGIN_COLUMNS: usize = 2;

/// A view showing the text of a buffer, with line numbers.
pub struct Editor {
    buffer: Buffer,
    scroll: Scroll,
    /// Limits computed by the last render, used when the next wheel event arrives.
    scroll_limits: ScrollLimits,
    /// Size of the area the text is drawn in, measured while painting. Zero until the first
    /// frame has been painted.
    text_area: Size<Pixels>,
    /// Length, in characters, of the longest line drawn so far. Finding the longest line of
    /// a large file would mean reading all of it, so horizontal scrolling goes as far as the
    /// widest line seen, like VS Code.
    longest_line_seen: usize,
}

impl Editor {
    pub fn new(buffer: Buffer) -> Self {
        Self {
            buffer,
            scroll: Scroll::default(),
            scroll_limits: ScrollLimits::default(),
            text_area: size(px(0.0), px(0.0)),
            longest_line_seen: 0,
        }
    }

    pub fn buffer(&self) -> &Buffer {
        &self.buffer
    }

    fn on_scroll_wheel(
        &mut self,
        event: &ScrollWheelEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // A mouse wheel reports lines, a trackpad pixels; this gives pixels for both. The
        // delta says how the content should move: negative y moves it up, which is scrolling
        // down, so it is subtracted from our distance-scrolled position.
        let delta = event.delta.pixel_delta(LINE_HEIGHT);
        let scrolled =
            self.scroll
                .scrolled_by(-f32::from(delta.x), -f32::from(delta.y), self.scroll_limits);
        if scrolled != self.scroll {
            self.scroll = scrolled;
            cx.notify();
        }
    }
}

impl Render for Editor {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = xm_theme::colors(cx);
        let line_height = f32::from(LINE_HEIGHT);
        let line_count = self.buffer.line_count();

        // Width of one character. The font is monospace, so one measurement is enough.
        let text_system = window.text_system();
        let font_id = text_system.resolve_font(&font(FONT_FAMILY));
        let char_width = text_system
            .ch_advance(font_id, FONT_SIZE)
            .ok()
            .filter(|width| *width > px(0.0))
            .unwrap_or(FONT_SIZE * 0.6);

        // Before the first paint the text area has not been measured; the window is at least
        // as tall, so using its height only builds a few rows too many, once.
        let viewport_height = if self.text_area.height > px(0.0) {
            self.text_area.height
        } else {
            window.viewport_size().height
        };

        let visible = visible_rows(
            self.scroll.y,
            line_height,
            f32::from(viewport_height),
            line_count,
        );
        let first_number = visible.rows.start + 1;
        let lines = display_lines(&self.buffer, visible.rows.clone(), TAB_SIZE);

        let longest_visible = lines.iter().map(|line| line.chars().count()).max();
        self.longest_line_seen = self.longest_line_seen.max(longest_visible.unwrap_or(0));
        let content_width = char_width * (self.longest_line_seen + RIGHT_MARGIN_COLUMNS) as f32;
        self.scroll_limits = ScrollLimits::new(
            line_count,
            line_height,
            f32::from(content_width),
            f32::from(self.text_area.width),
        );
        // The limits may have shrunk since the last wheel event (window resized).
        self.scroll = self.scroll.clamped(self.scroll_limits);

        // Every row, in both columns, has the same fixed height, which keeps a number next
        // to its line even when the line is empty.
        let row = || div().h(LINE_HEIGHT).flex_none();
        // Both columns are drawn shifted up by the hidden part of the first row.
        let shift_up = px(-visible.offset);

        // The gutter fits the largest line number of the whole file, so it does not change
        // width while scrolling. It is not affected by horizontal scrolling.
        let digits = line_count.to_string().len();
        let gutter = div()
            .flex_none()
            .w(char_width * digits as f32 + px(28.0))
            .overflow_hidden()
            .text_color(colors.editor_line_number)
            .child(
                div()
                    .relative()
                    .top(shift_up)
                    .flex()
                    .flex_col()
                    .items_end()
                    .pr_3()
                    .children(
                        (first_number..first_number + lines.len())
                            .map(|number| row().child(number.to_string())),
                    ),
            );

        // Remembers the size of the text area for the next frame. A canvas is an element
        // that only runs code while the window is laid out and painted.
        let editor = cx.entity();
        let measure = canvas(
            move |bounds, _window, cx| {
                editor.update(cx, |editor, _| editor.text_area = bounds.size);
            },
            |_, _, _, _| {},
        )
        .absolute()
        .size_full();

        // Long lines are not wrapped. The rows are moved left by the horizontal scroll and
        // what falls outside the column is clipped by `overflow_hidden`.
        let text = div()
            .flex_1()
            .min_w_0()
            .relative()
            .overflow_hidden()
            .child(measure)
            .child(
                div()
                    .relative()
                    .top(shift_up)
                    .left(px(-self.scroll.x))
                    .flex()
                    .flex_col()
                    .whitespace_nowrap()
                    .children(lines.into_iter().map(|line| row().child(line))),
            );

        div()
            .size_full()
            .flex()
            .overflow_hidden()
            .bg(colors.editor_background)
            .text_color(colors.editor_foreground)
            .font_family(FONT_FAMILY)
            .text_size(FONT_SIZE)
            .line_height(LINE_HEIGHT)
            .on_scroll_wheel(cx.listener(Self::on_scroll_wheel))
            .child(gutter)
            .child(text)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{
        Entity, Modifiers, ScrollDelta, TestAppContext, TouchPhase, VisualTestContext, point,
    };

    const SOURCE: &str =
        "fn main() {\n\tlet greeting = \"hello\";\n\n\tprintln!(\"{greeting}\");\n}\n";

    fn open_editor<'a>(
        text: &str,
        cx: &'a mut TestAppContext,
    ) -> (Entity<Editor>, &'a mut VisualTestContext) {
        cx.update(xm_theme::init);
        // Opening a window draws the view once; a panic while rendering fails the test.
        let buffer = Buffer::from(text);
        cx.add_window_view(|_, _| Editor::new(buffer))
    }

    /// Scrolls like a trackpad would: `dy` pixels down, `dx` pixels right.
    fn scroll_by(dx: f32, dy: f32, cx: &mut VisualTestContext) {
        cx.simulate_event(ScrollWheelEvent {
            position: point(px(200.0), px(200.0)),
            delta: ScrollDelta::Pixels(point(px(-dx), px(-dy))),
            modifiers: Modifiers::default(),
            touch_phase: TouchPhase::Moved,
        });
        cx.run_until_parked();
    }

    fn scroll_of(editor: &Entity<Editor>, cx: &mut VisualTestContext) -> (f32, f32) {
        editor.read_with(cx, |editor, _| (editor.scroll.x, editor.scroll.y))
    }

    #[gpui::test]
    fn editor_opens_on_a_multi_line_string(cx: &mut TestAppContext) {
        let (editor, cx) = open_editor(SOURCE, cx);
        editor.read_with(cx, |editor, _| {
            assert_eq!(editor.buffer().line_count(), 6);
            assert_eq!(editor.buffer().text(), SOURCE);
        });
    }

    #[gpui::test]
    fn empty_editor_renders(cx: &mut TestAppContext) {
        let (editor, cx) = open_editor("", cx);
        editor.read_with(cx, |editor, _| assert!(editor.buffer().is_empty()));
        // Nothing to scroll.
        scroll_by(50.0, 50.0, cx);
        assert_eq!(scroll_of(&editor, cx), (0.0, 0.0));
    }

    #[gpui::test]
    fn wheel_scrolls_a_large_buffer_vertically_within_limits(cx: &mut TestAppContext) {
        let line_count = 100_000;
        let text = "let x = 1;\n".repeat(line_count - 1);
        let (editor, cx) = open_editor(&text, cx);
        let line_height = f32::from(LINE_HEIGHT);

        scroll_by(0.0, 250.0, cx);
        assert_eq!(scroll_of(&editor, cx), (0.0, 250.0));

        // Far past the end: stops with the last line at the top.
        scroll_by(0.0, 1.0e9, cx);
        assert_eq!(
            scroll_of(&editor, cx).1,
            (line_count - 1) as f32 * line_height
        );

        // And back past the start.
        scroll_by(0.0, -2.0e9, cx);
        assert_eq!(scroll_of(&editor, cx), (0.0, 0.0));
    }

    #[gpui::test]
    fn wheel_scrolls_horizontally_only_as_far_as_the_longest_line(cx: &mut TestAppContext) {
        // Short lines fit: no horizontal scrolling at all.
        let (editor, cx) = open_editor(SOURCE, cx);
        scroll_by(300.0, 0.0, cx);
        assert_eq!(scroll_of(&editor, cx), (0.0, 0.0));
    }

    #[gpui::test]
    fn a_long_line_can_be_scrolled_into_view(cx: &mut TestAppContext) {
        let text = format!("short\n{}\nshort", "x".repeat(5000));
        let (editor, cx) = open_editor(&text, cx);

        scroll_by(300.0, 0.0, cx);
        assert_eq!(scroll_of(&editor, cx), (300.0, 0.0));

        // Clamped where the end of the line reaches the right edge: further scrolling
        // changes nothing.
        scroll_by(1.0e9, 0.0, cx);
        let (max_x, _) = scroll_of(&editor, cx);
        assert!(max_x > 300.0);
        scroll_by(500.0, 0.0, cx);
        assert_eq!(scroll_of(&editor, cx), (max_x, 0.0));
    }
}
