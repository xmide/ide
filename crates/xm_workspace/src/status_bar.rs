//! The status bar: the registered items, drawn at the bottom of the window, and what there is
//! to say about the active editor.

use gpui::{App, Context, Div, Entity, MouseButton, SharedString, div, prelude::*};
use xm_editor::Editor;
use xm_project::{FileFormat, LineEnding};
use xm_text::{Buffer, Point, Selection};

use crate::indentation_popup::indentation_name;
use crate::status_popup::StatusPopupKind;
use crate::{StatusAlignment, StatusBarRegistry, Workspace};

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
    /// The editor of the active tab. `None` if that is not a text editor: the status bar then
    /// says nothing of what follows.
    pub(crate) fn active_editor(&self, cx: &App) -> Option<Entity<Editor>> {
        self.area.pane.read(cx).active_editor().cloned()
    }

    /// What the status bar says of the main cursor of the active editor.
    pub(crate) fn position_status(&self, cx: &App) -> Option<SharedString> {
        let editor = self.active_editor(cx)?.read(cx);
        Some(position_text(editor.selection(), editor.buffer()).into())
    }

    /// How the active editor's file is written, and will be when it is saved. A text that was
    /// never saved gets the default.
    fn active_format(&self, cx: &App) -> Option<FileFormat> {
        let view = self.active_editor(cx)?.entity_id();
        let mut files = self.open_files.iter();
        let file = files.find(|file| file.views.contains(&view));
        Some(file.and_then(|file| file.format).unwrap_or_default())
    }

    /// How the lines of the active editor's file end.
    pub(crate) fn line_ending_status(&self, cx: &App) -> Option<SharedString> {
        Some(match self.active_format(cx)?.line_ending {
            LineEnding::Lf => "LF".into(),
            LineEnding::CrLf => "CRLF".into(),
        })
    }

    /// The encoding of the active editor's file. Only UTF-8 is opened.
    pub(crate) fn encoding_status(&self, cx: &App) -> Option<SharedString> {
        Some(match self.active_format(cx)?.byte_order_mark {
            true => "UTF-8 with BOM".into(),
            false => "UTF-8".into(),
        })
    }

    /// How the text of the active editor is indented, or the default if it does not tell.
    pub(crate) fn indentation_status(&self, cx: &App) -> Option<SharedString> {
        let document = self.active_editor(cx)?.read(cx).document().read(cx);
        Some(indentation_name(document.indentation()))
    }

    /// Registered items: left ones from the left edge, right ones up to the right edge.
    pub(crate) fn render_status_bar(&self, cx: &mut Context<Self>) -> Div {
        let language_servers = self.render_language_servers_item(cx);
        // The problems found in the files of this window, after the items on the left.
        let problems = self.render_problems_status(cx);
        let repository = self.render_repository_status(cx);
        // First of all, the machine the window works on, if it is another.
        let remote = self.render_remote_status(cx);
        let agent = self.render_agent_status(cx);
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
        // And what is being debugged from it.
        let debugging = self.debug_status();
        // On the right, before the items there.
        let position = self.position_status(cx).map(|position| {
            let open = cx.listener(|this, _, window, cx| this.toggle_go_to_line_in_tab(window, cx));
            div()
                .id("cursor-position")
                .debug_selector(|| "cursor-position".into())
                .cursor_pointer()
                .on_click(open)
                .child(position)
        });
        let line_ending = self.line_ending_status(cx);
        let encoding = self.encoding_status(cx);
        let indentation = self.indentation_status(cx).map(|indentation| {
            let open = cx.listener(|this, _, window, cx| {
                this.toggle_status_popup(StatusPopupKind::Indentation, window, cx)
            });
            div()
                .id("indentation")
                .debug_selector(|| "indentation".into())
                .cursor_pointer()
                .on_click(open)
                .child(indentation)
        });

        div()
            .h(xm_theme::sizes(cx).status_bar_height)
            .flex_none()
            .flex()
            .items_center()
            .justify_between()
            .px_3()
            .overflow_hidden()
            .text_xs()
            .text_color(colors.frame_text)
            // A press here does not take the keyboard from where it is.
            .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
            .child(
                side(StatusAlignment::Left)
                    .children(remote)
                    .children(repository)
                    .children(problems)
                    .children(debugging)
                    .children(agent),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_4()
                    .children(position)
                    .children(line_ending)
                    .children(encoding)
                    .children(indentation)
                    .children(language_servers)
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
