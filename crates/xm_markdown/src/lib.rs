//! Markdown, read and drawn the way the IDE shows it everywhere (decision-42).
//!
//! [`Markdown::new`] reads a text and [`Markdown::draw`] gives what is drawn of it. What
//! happens with the mouse and the keys is for whoever shows it; [`Shown`] says which text or
//! link is under a point.
//!
//! - `read`: from the text to a flat list of blocks.
//! - `draw`: the blocks on screen.
//! - `starts`: where the blocks start, to cut a long text.
//! - `table`: those that are the cells of a table.

mod draw;
mod read;
mod starts;
mod table;

pub use draw::{
    CodeHighlighter, Highlight, Link, Look, Markdown, Shown, is_for_the_system, link_tooltip,
    shown_target,
};
pub use read::{Place, harmless, is_hidden};
pub use starts::{Start, StartKind, starts};
