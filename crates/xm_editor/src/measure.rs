//! Where the characters of a line are drawn, across.
//!
//! In a monospace font every character is one cell wide, so a position is a count of
//! cells. That stops being true as soon as a line has anything else: an emoji is about two
//! cells, a flag is two code points drawn as one picture, a combining accent takes no room
//! at all, and a character the font lacks comes from another font with its own widths. For
//! such a line the only one who knows is the text system that lays it out, so it is asked.
//!
//! A line can also be drawn with texts in it that are not part of it (see `decorations`):
//! its *insets*. Everything after one is drawn further right by its width.

use gpui::{Hsla, Pixels, ShapedLine, TextRun, Window, font};

use crate::display::{display_column, drawn_offset, expand_tabs};
use crate::settings::EditorOptions;

/// One line of the buffer, measured: gives the horizontal place of any position on it.
pub(crate) struct LineMeasure<'a> {
    line: &'a str,
    char_width: Pixels,
    tab_size: usize,
    /// The line as the text system lays it out. `None` for a line of only ASCII, which is
    /// nearly all of them: there counting cells is exact, and much cheaper.
    shaped: Option<ShapedLine>,
    /// The texts drawn inside the line that are not part of it: the byte column each is
    /// drawn at and how wide it is, sorted by column.
    insets: Vec<(usize, Pixels)>,
    /// Which of them are parts of the suggestion at the cursor (`suggestion.rs`), in order.
    suggested: Vec<usize>,
    /// If that has several lines, `line` is only what is before the cursor, and this is the last
    /// of them with the rest of the line after it (`suggestion_places.rs`).
    rest: Option<Box<LineMeasure<'a>>>,
}

impl<'a> LineMeasure<'a> {
    /// `line` is the line's text without its ending and `char_width` the width of a cell.
    pub(crate) fn new(
        line: &'a str,
        char_width: Pixels,
        options: &EditorOptions,
        window: &Window,
    ) -> Self {
        let shaped = (!line.is_ascii()).then(|| {
            // The same text, font and size the row is drawn with.
            let drawn = expand_tabs(line, options.tab_size);
            let run = TextRun {
                len: drawn.len(),
                font: font(options.font_family.clone()),
                color: Hsla::default(),
                background_color: None,
                underline: None,
                strikethrough: None,
            };
            window
                .text_system()
                .shape_line(drawn.into(), options.font_size, &[run], None)
        });
        Self {
            line,
            char_width,
            tab_size: options.tab_size,
            shaped,
            insets: Vec::new(),
            suggested: Vec::new(),
            rest: None,
        }
    }

    /// The same line drawn with `insets` in it: the byte column and the width of each,
    /// sorted by column.
    pub(crate) fn with_insets(mut self, insets: Vec<(usize, Pixels)>) -> Self {
        self.insets = insets;
        self
    }

    /// The same with a part of the suggestion drawn at byte `column`, so wide: before whatever
    /// else is drawn there, for it goes on from the cursor. They are given in order.
    pub(crate) fn with_suggestion(mut self, column: usize, width: Pixels) -> Self {
        let at = self.insets.partition_point(|(place, _)| *place < column);
        self.insets.insert(at, (column, width));
        self.suggested.push(at);
        self
    }

    /// The same with what is after the cursor measured by `rest`.
    pub(crate) fn with_rest(mut self, rest: LineMeasure<'a>) -> Self {
        self.rest = Some(Box::new(rest));
        self
    }

    pub(crate) fn rest(&self) -> Option<&LineMeasure<'a>> {
        self.rest.as_deref()
    }

    /// The byte column its text ends at.
    pub(crate) fn end(&self) -> usize {
        self.line.len()
    }

    /// How much further right than [`Self::x`] the character at byte `column` is drawn: by
    /// the suggestion, if it is there.
    pub(crate) fn pushed(&self, column: usize) -> Pixels {
        let mut suggested = self.suggested.iter().map(|at| self.insets[*at]);
        let here = suggested.find(|(at, _)| *at == column);
        here.map_or(Pixels::ZERO, |(_, width)| width)
    }

    /// How wide the whole line is drawn, its insets included, but for [`Self::rest`].
    pub(crate) fn width(&self) -> Pixels {
        let insets = self.insets.iter().map(|(_, width)| *width);
        insets.fold(self.text_x(self.line.len()), |width, inset| width + inset)
    }

    /// How far from the start of the line the position at byte `column` is drawn. A column
    /// past the end counts as the end. An inset at the column itself is drawn after the
    /// position: a cursor there is on its left.
    pub(crate) fn x(&self, column: usize) -> Pixels {
        let before = self.insets.iter().take_while(|(at, _)| *at < column);
        before.fold(self.text_x(column), |x, (_, width)| x + *width)
    }

    /// Where each inset is drawn across the line, in their order; not the suggestion.
    pub(crate) fn inset_spans(&self) -> impl Iterator<Item = std::ops::Range<Pixels>> + '_ {
        let mut before = Pixels::ZERO;
        let spans = self.insets.iter().map(move |(column, width)| {
            let start = self.text_x(*column) + before;
            before += *width;
            start..start + *width
        });
        let others = spans
            .enumerate()
            .filter(|(at, _)| !self.suggested.contains(at));
        others.map(|(_, span)| span)
    }

    /// Where a place `x` across the line as it is drawn would be if the line had no
    /// insets: the room they take is removed, and a place on one is where it starts.
    pub(crate) fn without_insets(&self, x: Pixels) -> Pixels {
        let (mut removed, mut before) = (Pixels::ZERO, Pixels::ZERO);
        for (column, width) in &self.insets {
            let start = self.text_x(*column) + before;
            if x <= start {
                break;
            }
            removed += (x - start).min(*width);
            before += *width;
        }
        x - removed
    }

    /// [`Self::x`] for the line's own text, as if it had no insets.
    pub(crate) fn text_x(&self, column: usize) -> Pixels {
        match &self.shaped {
            None => self.char_width * display_column(self.line, column, self.tab_size) as f32,
            Some(shaped) => shaped.x_for_index(drawn_offset(self.line, column, self.tab_size)),
        }
    }
}
