//! Draws a table: each column as wide as its widest cell, or less where there is no room.

use gpui::{App, Hsla, Pixels, SharedString, StyledText, TextRun, Window, div, prelude::*, px};

use crate::read::{Block, BlockKind, Side};

/// What is left free at each side of the text of a cell.
const PADDING: Pixels = px(8.0);
/// A column is not made narrower than this, with its padding, to make room for the others.
const MIN_WIDTH: Pixels = px(64.0);

pub(crate) struct Cell {
    column: usize,
    side: Side,
    text: SharedString,
    /// How the text is drawn, to measure it.
    runs: Vec<TextRun>,
    styled: StyledText,
}

impl Cell {
    pub(crate) fn new(block: &Block, styled: StyledText, runs: Vec<TextRun>) -> Self {
        let (column, side) = match block.kind {
            BlockKind::Cell { column, side, .. } => (column, side),
            _ => (0, Side::Left),
        };
        Self {
            column,
            side,
            text: block.text.clone(),
            runs,
            styled,
        }
    }
}

/// The table is put together when it is laid out, as its texts cannot be measured before.
#[derive(IntoElement)]
pub(crate) struct Table {
    /// Row by row, the first one the header.
    pub(crate) cells: Vec<Cell>,
    pub(crate) size: Pixels,
    pub(crate) border: Hsla,
    /// Behind the header.
    pub(crate) header: Hsla,
}

impl RenderOnce for Table {
    fn render(self, window: &mut Window, _cx: &mut App) -> impl IntoElement {
        let mut widths: Vec<Pixels> = Vec::new();
        for cell in &self.cells {
            let text = window.text_system();
            let line = text.shape_line(cell.text.clone(), self.size, &cell.runs, None);
            // A whole number, or the last letter could go to the next line.
            let width = line.width.ceil() + PADDING * 2.0 + px(1.0);
            match widths.get_mut(cell.column) {
                Some(widest) => *widest = width.max(*widest),
                None => widths.push(width),
            }
        }
        let all = widths.iter().fold(px(2.0), |all, width| all + *width);

        let mut rows = Vec::new();
        for cell in self.cells {
            if cell.column == 0 {
                let is_header = rows.is_empty();
                rows.push(div().flex().map(|row| match is_header {
                    true => row.bg(self.header),
                    false => row.border_t_1().border_color(self.border),
                }));
            }
            let width = widths[cell.column];
            let drawn = div()
                .flex()
                .w(width)
                .min_w(width.min(MIN_WIDTH))
                .px(PADDING)
                .py(px(3.0))
                .when(cell.column > 0, |this| {
                    this.border_l_1().border_color(self.border)
                })
                .map(|this| match cell.side {
                    Side::Left => this,
                    Side::Center => this.justify_center(),
                    Side::Right => this.justify_end(),
                })
                .child(div().min_w_0().child(cell.styled));
            if let Some(row) = rows.pop() {
                rows.push(row.child(drawn));
            }
        }
        div()
            .debug_selector(|| "markdown-table".into())
            // Not `all` and at most the whole: in a column it was laid out as high as its rows
            // are at `all`, and those that take more lines were cut.
            .w_full()
            .max_w(all)
            .overflow_hidden()
            .rounded_sm()
            .border_1()
            .border_color(self.border)
            .children(rows)
    }
}
