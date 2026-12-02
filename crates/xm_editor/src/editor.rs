use gpui::{Context, Window, div, prelude::*};
use xm_text::Buffer;

use crate::display::display_lines;
use crate::settings::{FONT_FAMILY, FONT_SIZE, LINE_HEIGHT, TAB_SIZE};

/// A view showing the text of a buffer, with line numbers.
pub struct Editor {
    buffer: Buffer,
}

impl Editor {
    pub fn new(buffer: Buffer) -> Self {
        Self { buffer }
    }

    pub fn buffer(&self) -> &Buffer {
        &self.buffer
    }
}

impl Render for Editor {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = xm_theme::colors(cx);

        // There is no scrolling yet, so lines below the bottom of the window can never be
        // seen: do not build them. The window is at least as tall as the editor.
        let rows_that_fit = (window.viewport_size().height / LINE_HEIGHT).ceil() as usize;
        let lines = display_lines(&self.buffer, rows_that_fit, TAB_SIZE);

        // Every row, in both columns, has the same fixed height, which keeps a number next
        // to its line even when the line is empty.
        let row = || div().h(LINE_HEIGHT).flex_none();

        // The gutter is as wide as its widest number; numbers are pushed to its right edge.
        let gutter = div()
            .flex_none()
            .flex()
            .flex_col()
            .items_end()
            .pl_4()
            .pr_3()
            .text_color(colors.editor_line_number)
            .children((1..=lines.len()).map(|number| row().child(number.to_string())));

        // Long lines are not wrapped; what does not fit is clipped by `overflow_hidden`.
        let text = div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .overflow_hidden()
            .whitespace_nowrap()
            .children(lines.into_iter().map(|line| row().child(line)));

        div()
            .size_full()
            .flex()
            .overflow_hidden()
            .bg(colors.editor_background)
            .text_color(colors.editor_foreground)
            .font_family(FONT_FAMILY)
            .text_size(FONT_SIZE)
            .line_height(LINE_HEIGHT)
            .child(gutter)
            .child(text)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::TestAppContext;

    const SOURCE: &str =
        "fn main() {\n\tlet greeting = \"hello\";\n\n\tprintln!(\"{greeting}\");\n}\n";

    #[gpui::test]
    fn editor_opens_on_a_multi_line_string(cx: &mut TestAppContext) {
        cx.update(xm_theme::init);
        // Opening a window draws the view once; a panic while rendering fails the test.
        let (editor, cx) = cx.add_window_view(|_, _| Editor::new(Buffer::from(SOURCE)));

        editor.read_with(cx, |editor, _| {
            assert_eq!(editor.buffer().line_count(), 6);
            assert_eq!(editor.buffer().text(), SOURCE);
        });
    }

    #[gpui::test]
    fn empty_editor_renders(cx: &mut TestAppContext) {
        cx.update(xm_theme::init);
        let (editor, cx) = cx.add_window_view(|_, _| Editor::new(Buffer::new()));
        editor.read_with(cx, |editor, _| assert!(editor.buffer().is_empty()));
    }
}
