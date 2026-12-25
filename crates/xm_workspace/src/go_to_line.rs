//! Go to Line: a popup that asks for a line of the active editor, and the column if the user
//! wants, and puts the cursor there. The position in the status bar opens it too.
//!
//! With the keyboard in a text that is only read, as that of the Output panel, of the Local
//! history or of a plugin's view, it is about that one, also in the window of a dock.

use gpui::{App, Context, Entity, Focusable, SharedString, Window, prelude::*};
use xm_editor::Editor;
use xm_text::{Buffer, Point, Selection};

use crate::{CommandPalette, PaletteEvent, Workspace};

/// The id of the command.
pub(crate) const GO_TO_LINE_ID: &str = "workspace.go_to_line";

/// The line and the column a text asks for, counted from one as the user sees them: `12`,
/// `12:5` or `12,5`. `None` if it is something else.
fn parse(text: &str) -> Option<(usize, Option<usize>)> {
    let number = |text: &str| Some(text.trim().parse::<usize>().ok()?.max(1));
    match text.split_once([':', ',']) {
        // The column is still to be typed.
        Some((line, column)) if column.trim().is_empty() => Some((number(line)?, None)),
        Some((line, column)) => Some((number(line)?, Some(number(column)?))),
        None => Some((number(text)?, None)),
    }
}

/// Where that is in `buffer`, with the column in characters as in the status bar. Past the
/// last line it is in the last one, and past the end of a line at its end.
fn offset_of((line, column): (usize, Option<usize>), buffer: &Buffer) -> usize {
    let line = line.min(buffer.line_count()) - 1;
    let text = buffer.line_text(line).unwrap_or_default();
    let mut starts = text.char_indices().map(|(at, _)| at);
    let column = starts.nth(column.unwrap_or(1) - 1).unwrap_or(text.len());
    let offset = buffer.point_to_offset(Point::new(line, column));
    offset.unwrap_or_default()
}

/// The text that is only read and has the keyboard in `window`, if one has.
pub(crate) fn read_only_text(window: &Window, cx: &App) -> Option<Entity<Editor>> {
    Editor::focused_in(window, cx).filter(|editor| editor.read(cx).is_read_only())
}

impl Workspace {
    /// Opens Go to Line for the read-only text that has the keyboard, or else for the active
    /// editor; or closes the popup that is open.
    pub fn toggle_go_to_line(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.command_palette.is_some() {
            self.close_command_palette(window, cx);
            return;
        }
        let editor = read_only_text(window, cx).or_else(|| self.active_editor(cx));
        if let Some(editor) = editor {
            self.go_to_line_in(editor, window, cx);
        }
    }

    /// [`Self::toggle_go_to_line`] for the active editor, wherever the keyboard is: from its
    /// position in the status bar.
    pub(crate) fn toggle_go_to_line_in_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.command_palette.is_some() {
            self.close_command_palette(window, cx);
        } else if let Some(editor) = self.active_editor(cx) {
            self.go_to_line_in(editor, window, cx);
        }
    }

    /// Asks for a line of `editor`.
    pub(crate) fn go_to_line_in(
        &mut self,
        editor: Entity<Editor>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // Where the popup is, and what gets the keyboard back: not the active tab.
        let read_only = editor.read(cx).is_read_only();
        self.palette_from = read_only.then(|| {
            let focused = editor.read(cx).focus_handle(cx);
            (window.window_handle(), Some(focused))
        });
        self.file_finder = None;
        self.search_everywhere = None;
        let shown = editor.clone();
        let check = move |text: &str, cx: &gpui::App| -> Result<SharedString, SharedString> {
            let lines = shown.read(cx).buffer().line_count();
            match parse(text) {
                Some((line, None)) => Ok(format!("Go to line {}", line.min(lines)).into()),
                Some((line, Some(column))) => {
                    let line = line.min(lines);
                    Ok(format!("Go to line {line}, column {column}").into())
                }
                None => Err(format!("A line from 1 to {lines}, or line:column").into()),
            }
        };
        let popup = cx.new(|cx| CommandPalette::ask("Line, or line:column", check, window, cx));
        let chosen = move |this: &mut Self,
                           _: &gpui::Entity<CommandPalette>,
                           event: &PaletteEvent,
                           window: &mut Window,
                           cx: &mut Context<Self>| {
            this.close_command_palette(window, cx);
            if let PaletteEvent::Confirmed(text) = event
                && let Some(place) = parse(text)
            {
                editor.update(cx, |editor, cx| {
                    let offset = offset_of(place, editor.buffer());
                    editor.jump_to(Selection::cursor(offset), cx);
                });
            }
        };
        let subscription = cx.subscribe_in(&popup, window, chosen);
        self.command_palette = Some((popup, subscription));
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_line_and_a_column_are_read_as_the_user_writes_them() {
        assert_eq!(parse("12"), Some((12, None)));
        assert_eq!(parse("12:5"), Some((12, Some(5))));
        assert_eq!(parse("12, 5"), Some((12, Some(5))));
        assert_eq!(parse("12:"), Some((12, None)));
        // Counted from one.
        assert_eq!(parse("0:0"), Some((1, Some(1))));
        for text in ["", "a", "12:a", "-1", ":5", "1:2:3"] {
            assert_eq!(parse(text), None, "{text}");
        }
    }

    #[test]
    fn a_place_that_is_not_there_is_the_nearest_one() {
        let buffer = Buffer::from("one\nñu!\nlast");
        let offset = |line, column| offset_of((line, column), &buffer);
        assert_eq!(offset(2, None), 4);
        // After the two characters, of three bytes.
        assert_eq!(offset(2, Some(3)), 7);
        assert_eq!(offset(2, Some(99)), 8);
        assert_eq!(offset(99, None), 9);
        assert_eq!(offset(99, Some(99)), buffer.len());
    }
}
