//! The status bar: the registered items, drawn at the bottom of the window, and what there is
//! to say about the active editor.

use gpui::{App, Context, Div, SharedString, div, prelude::*};
use xm_editor::Editor;
use xm_text::{Buffer, Point, Selection};

use crate::{STATUS_BAR_HEIGHT, StatusAlignment, StatusBarRegistry, Workspace};

/// Where the cursor of `selection` is, with line and column counted from 1, and how much is
/// selected: `68:39 (11 chars)`, `70:1 (40 chars, 3 lines)`.
fn position_text(selection: Selection, buffer: &Buffer) -> String {
    let point = |offset| {
        let offset = buffer.clip_offset(offset);
        buffer.offset_to_point(offset).unwrap_or_default()
    };
    let head = selection.head();
    let Point { line, column } = point(head);
    let column = buffer.char_count_in(head - column.min(head)..head);
    let position = format!("{}:{}", line + 1, column + 1);
    if selection.is_empty() {
        return position;
    }
    let range = selection.range();
    let chars = match buffer.char_count_in(range.clone()) {
        1 => "1 char".to_owned(),
        chars => format!("{chars} chars"),
    };
    // A selection that ends at the start of a line has nothing of that line.
    let (first, last) = (point(range.start).line, point(range.end));
    let lines = last.line - first + usize::from(last.column > 0);
    match lines {
        0 | 1 => format!("{position} ({chars})"),
        lines => format!("{position} ({chars}, {lines} lines)"),
    }
}

impl Workspace {
    /// What the status bar says of the main cursor of the active editor: nothing if the
    /// active tab is not a text editor.
    pub(crate) fn position_status(&self, cx: &App) -> Option<SharedString> {
        let view = self.pane.read(cx).active_view()?.clone();
        let editor = view.downcast::<Editor>().ok()?;
        let editor = editor.read(cx);
        Some(position_text(editor.selection(), editor.buffer()).into())
    }

    /// Registered items: left ones from the left edge, right ones up to the right edge.
    pub(crate) fn render_status_bar(&self, cx: &mut Context<Self>) -> Div {
        let colors = xm_theme::colors(cx);
        let side = |alignment| {
            let items: Vec<SharedString> = cx
                .try_global::<StatusBarRegistry>()
                .map(|registry| {
                    registry
                        .aligned(alignment)
                        .map(|item| item.text.clone())
                        .collect()
                })
                .unwrap_or_default();
            div().flex().items_center().gap_4().children(items)
        };
        // The problems the language servers of this window found, after the items on the left.
        let problems = self.problems_status();
        // And what is being debugged from it.
        let debugging = self.debug_status();
        // On the right, before the items there.
        let position = self.position_status(cx).map(|position| {
            div()
                .debug_selector(|| "cursor-position".into())
                .child(position)
        });

        div()
            .h(STATUS_BAR_HEIGHT)
            .flex_none()
            .flex()
            .items_center()
            .justify_between()
            .px_3()
            .overflow_hidden()
            .text_xs()
            .bg(colors.status_bar_background)
            .text_color(colors.status_bar_text)
            .child(
                side(StatusAlignment::Left)
                    .children(problems)
                    .children(debugging),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_4()
                    .children(position)
                    .child(side(StatusAlignment::Right)),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_position_counts_characters_from_one_and_tells_what_is_selected() {
        let buffer = Buffer::from("one\nñu🙂!\n\nlast");
        let text = |anchor, head| position_text(Selection::new(anchor, head), &buffer);
        assert_eq!(text(0, 0), "1:1");
        // After the three characters, of seven bytes.
        assert_eq!(text(11, 11), "2:4");
        assert_eq!(text(buffer.len(), buffer.len()), "4:5");

        // The position is where the cursor is, whichever way it was selected.
        assert_eq!(text(0, 3), "1:4 (3 chars)");
        assert_eq!(text(3, 0), "1:1 (3 chars)");
        assert_eq!(text(4, 6), "2:2 (1 char)");
        // A whole line with its end is one line, not two.
        assert_eq!(text(0, 4), "2:1 (4 chars)");
        assert_eq!(text(0, 6), "2:2 (5 chars, 2 lines)");
        assert_eq!(text(0, buffer.len()), "4:5 (14 chars, 4 lines)");
    }
}
