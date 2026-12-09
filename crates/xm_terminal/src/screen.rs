//! What a terminal shows: a grid of cells, the cursor and how much has scrolled away.

use alacritty_terminal::{
    Term,
    grid::Dimensions,
    index::{Column, Line, Point},
    term::{
        TermMode,
        cell::{Cell as GridCell, Flags},
    },
    vte::ansi::{Color as AnsiColor, NamedColor},
};

/// The colour of a cell's text or background. The theme decides what the first two and the
/// first 16 indexed ones look like; indexes from 16 are the fixed xterm 256-colour palette.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Color {
    /// The terminal's own text colour.
    Foreground,
    /// The terminal's own background colour.
    Background,
    Indexed(u8),
    Rgb(u8, u8, u8),
}

/// One cell of the grid.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Cell {
    pub character: char,
    /// Characters drawn over `character`: accents and other combining marks.
    pub combining: Vec<char>,
    /// Columns the cell takes: 2 for a wide character, 0 for the cell after one, else 1.
    pub width: u8,
    pub foreground: Color,
    pub background: Color,
    pub bold: bool,
    pub dim: bool,
    pub italic: bool,
    pub underline: bool,
    pub strikethrough: bool,
    /// The text is painted with the background colour and the background with the text's.
    pub inverse: bool,
    /// The text is not painted.
    pub hidden: bool,
    /// The cell is part of what the user selected.
    pub selected: bool,
}

/// Where the cursor is on the screen: both count from 0.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Cursor {
    pub line: usize,
    pub column: usize,
}

/// A terminal's screen at one moment.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Screen {
    /// The lines on screen from the top, each with one cell per column.
    pub lines: Vec<Vec<Cell>>,
    /// `None` when the program hides the cursor or the view has scrolled away from it.
    pub cursor: Option<Cursor>,
    /// Lines that have scrolled off the top and are still kept.
    pub scrollback: usize,
    /// How many lines the view has been scrolled back: 0 shows the newest lines.
    pub offset: usize,
}

impl Screen {
    /// The text of a line on screen, without the spaces at its end.
    pub fn line_text(&self, line: usize) -> String {
        let Some(cells) = self.lines.get(line) else {
            return String::new();
        };
        let mut text = String::new();
        for cell in cells.iter().filter(|cell| cell.width > 0) {
            text.push(cell.character);
            text.extend(&cell.combining);
        }
        text.truncate(text.trim_end().len());
        text
    }

    /// The text of every line on screen, one per line.
    pub fn text(&self) -> String {
        let lines: Vec<String> = (0..self.lines.len())
            .map(|line| self.line_text(line))
            .collect();
        lines.join("\n")
    }

    pub(crate) fn of<T>(term: &Term<T>) -> Self {
        let grid = term.grid();
        let offset = grid.display_offset();
        let selection = term
            .selection
            .as_ref()
            .and_then(|selection| selection.to_range(term));
        let lines = (0..grid.screen_lines())
            .map(|row| {
                let line = Line(row as i32 - offset as i32);
                let cells = (0..grid.columns()).map(|column| {
                    let at = Point::new(line, Column(column));
                    let selected = selection.is_some_and(|selection| selection.contains(at));
                    cell(&grid[at], selected)
                });
                cells.collect()
            })
            .collect();
        let at = grid.cursor.point;
        let row = at.line.0 + offset as i32;
        let shown = term.mode().contains(TermMode::SHOW_CURSOR)
            && (0..grid.screen_lines() as i32).contains(&row);
        Self {
            lines,
            cursor: shown.then_some(Cursor {
                line: row as usize,
                column: at.column.0,
            }),
            scrollback: grid.history_size(),
            offset,
        }
    }
}

fn cell(cell: &GridCell, selected: bool) -> Cell {
    let flags = cell.flags;
    let width = if flags.contains(Flags::WIDE_CHAR) {
        2
    } else if flags.intersects(Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER) {
        0
    } else {
        1
    };
    Cell {
        character: cell.c,
        combining: cell.zerowidth().map(<[char]>::to_vec).unwrap_or_default(),
        width,
        foreground: color(cell.fg),
        background: color(cell.bg),
        bold: flags.contains(Flags::BOLD),
        dim: flags.contains(Flags::DIM),
        italic: flags.contains(Flags::ITALIC),
        underline: flags.intersects(Flags::ALL_UNDERLINES),
        strikethrough: flags.contains(Flags::STRIKEOUT),
        inverse: flags.contains(Flags::INVERSE),
        hidden: flags.contains(Flags::HIDDEN),
        selected,
    }
}

fn color(color: AnsiColor) -> Color {
    match color {
        AnsiColor::Spec(rgb) => Color::Rgb(rgb.r, rgb.g, rgb.b),
        AnsiColor::Indexed(index) => Color::Indexed(index),
        AnsiColor::Named(NamedColor::Background) => Color::Background,
        AnsiColor::Named(named) => {
            // The 16 colours of the palette come first, in the palette's order; the dim ones
            // are the first 8 again, and the cell says it is dim.
            let dim = NamedColor::DimBlack as usize..=NamedColor::DimWhite as usize;
            match named as usize {
                index @ 0..16 => Color::Indexed(index as u8),
                index if dim.contains(&index) => Color::Indexed((index - dim.start()) as u8),
                _ => Color::Foreground,
            }
        }
    }
}
