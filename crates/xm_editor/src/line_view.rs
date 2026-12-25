//! A view of some feature's shown under a line of the editor: a field to type a
//! breakpoint's condition in, say.
//!
//! The editor does not know what the view is for. Whoever wants one gives it with
//! [`Editor::show_under_line`] and takes it away with [`Editor::hide_under_line`]; there is
//! one at a time. It is drawn over the text below its line, as wide as the text area, and
//! moves with the line as the text scrolls; while the line is out of view it is not drawn.
//! It stays under the line of that number: if the text is edited, its owner says where it
//! goes now.
//!
//! The view is inside the editor, so keys pressed in it would go on to the editor when the
//! view does not use them: enter in a text field would break the editor's line. Those keys
//! are stopped around the view (`actions::keep_from_host`); a view that wants enter handles
//! [`Newline`](crate::Newline) itself.

use std::ops::Range;

use gpui::{
    AnyElement, AnyView, Context, Corner, Pixels, anchored, deferred, div, point, prelude::*, px,
};

use crate::editor::Editor;

pub(crate) struct LineView {
    line: usize,
    view: AnyView,
}

impl Editor {
    /// Shows `view` under `line` (the first line is 0), in place of the one shown before.
    pub fn show_under_line(
        &mut self,
        line: usize,
        view: impl Into<AnyView>,
        cx: &mut Context<Self>,
    ) {
        let view = view.into();
        self.line_view = Some(LineView { line, view });
        cx.notify();
    }

    /// Takes away the view shown under a line, if there is one.
    pub fn hide_under_line(&mut self, cx: &mut Context<Self>) {
        if self.line_view.take().is_some() {
            cx.notify();
        }
    }

    /// Scrolls so that `line` is in view and a view as high as `height` has room under it, no
    /// further than that.
    pub fn make_room_under(&mut self, line: usize, height: Pixels, cx: &mut Context<Self>) {
        let line = self.line_drawn_for(line);
        let own = self.rows.rows_of(line) + usize::from(self.rows.has_below(line));
        let row = self.rows.first_row(line);
        let line_height = f32::from(self.options.line_height);
        let end = line_height * (row + own) as f32 + f32::from(height);
        let least = (end - f32::from(self.text_area.height)).min(self.scroll_limits.max_y);
        let most = line_height * row as f32;
        let to = self.scroll.y.min(most).max(least).max(0.0);
        if self.scroll.y != to {
            self.scroll.y = to;
            cx.notify();
        }
    }

    /// `line`, or the one that is drawn over it if it is folded away.
    fn line_drawn_for(&self, line: usize) -> usize {
        let drawn = |line: &usize| self.rows.rows_of(*line) > 0;
        (0..=line).rev().find(drawn).unwrap_or(line)
    }

    /// The line a view is shown under.
    pub fn line_with_view(&self) -> Option<usize> {
        self.line_view.as_ref().map(|shown| shown.line)
    }

    /// The view, placed under its line, if that is one of the visible lines `rows`.
    pub(crate) fn render_line_view(&self, rows: Range<usize>) -> Option<AnyElement> {
        let shown = self.line_view.as_ref()?;
        let line = self.line_drawn_for(shown.line);
        if !rows.contains(&line) || self.rows.rows_of(line) == 0 {
            return None;
        }
        // Under the last row of its line, and the one after it for what is after the line.
        let own = self.rows.rows_of(line) + usize::from(self.rows.has_below(line));
        let under = self.rows.first_row(line) + own;
        let top = self.options.line_height * under as f32 - px(self.scroll.y);
        // A line cut off by the bottom of the editor has nothing under it to draw on.
        if top >= self.text_area.height {
            return None;
        }
        // It takes the clicks on it: the text under it is not what was meant.
        let view = crate::actions::keep_from_host(div())
            .occlude()
            .w(self.text_area.width)
            .child(shown.view.clone());
        let anchored = anchored()
            .anchor(Corner::TopLeft)
            .position(self.text_origin + point(px(0.0), top))
            .child(view);
        Some(deferred(anchored).into_any_element())
    }
}

#[cfg(test)]
mod tests {
    use gpui::{Modifiers, TestAppContext, VisualTestContext, Window};

    use super::*;
    use crate::editor::tests::open_editor;
    use crate::settings::LINE_HEIGHT;

    /// A box two lines high.
    struct Note;

    impl Render for Note {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div().h(LINE_HEIGHT * 2.0).w_full().child("a note")
        }
    }

    #[gpui::test]
    fn a_view_under_a_line_covers_the_text_below_it_until_taken_away(cx: &mut TestAppContext) {
        let text = "line\n".repeat(200);
        let (editor, cx) = open_editor(&text, cx);
        // A click in the middle of the line of that number; says where the cursor is then.
        let click_on = |line: f32, cx: &mut VisualTestContext| {
            let origin = editor.read_with(cx, |editor, _| editor.text_origin);
            let position = origin + point(px(1.0), LINE_HEIGHT * (line + 0.5));
            cx.simulate_click(position, Modifiers::default());
            editor.read_with(cx, |editor, _| editor.selection().head())
        };
        assert_eq!(click_on(1.0, cx), 5);

        let note = cx.new(|_| Note);
        editor.update(cx, |editor, cx| editor.show_under_line(1, note.clone(), cx));
        cx.run_until_parked();
        assert_eq!(
            editor.read_with(cx, |editor, _| editor.line_with_view()),
            Some(1)
        );
        // The two lines under it are covered; the one after them is not.
        assert_eq!((click_on(2.0, cx), click_on(3.0, cx)), (5, 5));
        assert_eq!(click_on(4.0, cx), 20);

        // Scrolled out of view, it covers nothing; it is back with its line.
        let scroll_to = |y: f32, cx: &mut VisualTestContext| {
            editor.update(cx, |editor, cx| {
                editor.scroll.y = y;
                cx.notify();
            });
            cx.run_until_parked();
        };
        scroll_to(f32::from(LINE_HEIGHT) * 100.0, cx);
        assert_eq!(click_on(2.0, cx), 102 * 5);
        scroll_to(0.0, cx);
        assert_eq!(click_on(2.0, cx), 102 * 5);

        editor.update(cx, |editor, cx| editor.hide_under_line(cx));
        cx.run_until_parked();
        assert_eq!(
            editor.read_with(cx, |editor, _| editor.line_with_view()),
            None
        );
        assert_eq!(click_on(2.0, cx), 10);
    }
}
