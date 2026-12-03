//! Where the characters of a line are drawn, across.
//!
//! In a monospace font every character is one cell wide, so a position is a count of
//! cells. That stops being true as soon as a line has anything else: an emoji is about two
//! cells, a flag is two code points drawn as one picture, a combining accent takes no room
//! at all, and a character the font lacks comes from another font with its own widths. For
//! such a line the only one who knows is the text system that lays it out, so it is asked.

use gpui::{Hsla, Pixels, ShapedLine, TextRun, Window, font};

use crate::display::{display_column, drawn_offset, expand_tabs};
use crate::settings::{FONT_FAMILY, FONT_SIZE, TAB_SIZE};

/// One line of the buffer, measured: gives the horizontal place of any position on it.
pub(crate) struct LineMeasure<'a> {
    line: &'a str,
    char_width: Pixels,
    /// The line as the text system lays it out. `None` for a line of only ASCII, which is
    /// nearly all of them: there counting cells is exact, and much cheaper.
    shaped: Option<ShapedLine>,
}

impl<'a> LineMeasure<'a> {
    /// `line` is the line's text without its ending and `char_width` the width of a cell.
    pub(crate) fn new(line: &'a str, char_width: Pixels, window: &Window) -> Self {
        let shaped = (!line.is_ascii()).then(|| {
            // The same text, font and size the row is drawn with.
            let drawn = expand_tabs(line, TAB_SIZE);
            let run = TextRun {
                len: drawn.len(),
                font: font(FONT_FAMILY),
                color: Hsla::default(),
                background_color: None,
                underline: None,
                strikethrough: None,
            };
            window
                .text_system()
                .shape_line(drawn.into(), FONT_SIZE, &[run], None)
        });
        Self {
            line,
            char_width,
            shaped,
        }
    }

    /// How wide the whole line is drawn.
    pub(crate) fn width(&self) -> Pixels {
        self.x(self.line.len())
    }

    /// How far from the start of the line the position at byte `column` is drawn. A column
    /// past the end counts as the end.
    pub(crate) fn x(&self, column: usize) -> Pixels {
        match &self.shaped {
            None => self.char_width * display_column(self.line, column, TAB_SIZE) as f32,
            Some(shaped) => shaped.x_for_index(drawn_offset(self.line, column, TAB_SIZE)),
        }
    }
}
