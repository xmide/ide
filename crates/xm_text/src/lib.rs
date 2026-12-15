//! Text as the editor sees it: a [`Buffer`] that can be read and edited efficiently.
//!
//! This crate is a pure model. It knows nothing about windows, fonts or files.
//!
//! # Positions
//!
//! A position in a buffer is written in one of two ways:
//!
//! - an **offset**: the number of UTF-8 bytes before the position;
//! - a [`Point`]: a line number and the number of bytes before the position on that line.
//!
//! Not every offset is a place where text can be cut. A position is *valid* when it is
//! inside the buffer, not in the middle of a multi-byte character, and not between the two
//! halves of a `\r\n` line ending. Everything here rejects invalid positions with a
//! [`PositionError`] instead of panicking or corrupting the text.
//!
//! A cursor is stricter: it also stays out of a *grapheme cluster*, the group of code
//! points a reader takes for one character (a letter with a combining accent, a flag, an
//! emoji family). [`Buffer::clip_offset`] and everything that moves a cursor only give such
//! positions. See `grapheme.rs`.
//!
//! # Lines
//!
//! Lines end with `\n`, `\r\n` or a lone `\r`. The line ending belongs to the line it ends
//! but is not part of the line's content, so a column never points into it. A buffer always
//! has at least one line; text ending with a line break has a last, empty line.

//!
//! # Cursor and selection
//!
//! A [`Selection`] is where the user is in the text: an anchor and a head, equal for a plain
//! cursor. It is moved with a [`Movement`], which computes a new selection from the buffer
//! and always lands on a valid position. With several cursors there are several, kept in
//! order and apart in a [`Selections`].
//!
//! # Undo and redo
//!
//! A [`History`] records the edits made to a buffer, in groups, and can take them back or
//! make them again, giving the selection to restore each time.
//!
//! # Indentation
//!
//! [`Indentation::detect`] tells what a level of indentation is in a text, from the text.
//!
//! # Highlighting
//!
//! A [`HighlightSpan`] says what a stretch of the buffer is (a [`SyntaxKind`]: keyword,
//! string, comment, ...). This crate only defines them; a parser makes them and the editor
//! colours them.

mod buffer;
mod grapheme;
mod highlight;
mod history;
mod indentation;
mod selection;
mod selections;

pub use buffer::{Buffer, Point, PositionError};
pub use highlight::{HighlightSpan, SyntaxKind};
pub use history::History;
pub use indentation::Indentation;
pub use selection::{Movement, Selection};
pub use selections::Selections;
