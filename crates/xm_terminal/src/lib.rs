//! A program running on a pseudo-terminal, and the screen it draws.
//!
//! This crate is a pure model: it knows nothing about windows. The pseudo-terminal and the
//! terminal emulation are those of the `alacritty_terminal` crate (decision-31), which holds
//! the pseudo-terminal of each operating system; none of its types are given out.
//!
//! - `terminal`: the program on its pseudo-terminal: started, written to, resized, scrolled.
//! - `screen`: what the program has drawn, as cells to paint.
//! - `platform`: which shell is the user's, and how a program is ended with those it started.

mod platform;
mod screen;
mod terminal;

pub use platform::user_shell;
pub use screen::{Cell, Color, Cursor, Screen};
pub use terminal::{
    DEFAULT_SCROLLBACK, MouseAction, MouseButton as TerminalMouseButton, MousePlace, Palette,
    Position, SelectionKind, Size, Terminal, TerminalEvent, TerminalOptions,
};
