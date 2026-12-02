//! The code editor view.
//!
//! An [`Editor`] shows the text of an `xm_text::Buffer` and scrolls through it. There is no
//! cursor and no typing yet. Only the lines on screen are built each frame, so the size of
//! the file does not matter.
//!
//! - `settings`: font size, line height, tab size. Constants until user settings exist.
//! - `platform`: what differs per operating system (the default monospace font).
//! - `display`: turning buffer lines into what is drawn (tab expansion), without any GPUI.
//! - `scroll`: the scroll position, its limits and the rows it makes visible, also pure.

mod actions;
mod display;
mod editor;
mod platform;
mod scroll;
pub mod settings;

pub use actions::*;
pub use editor::Editor;
