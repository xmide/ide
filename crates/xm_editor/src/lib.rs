//! The code editor view.
//!
//! An [`Editor`] shows the text of an `xm_text::Buffer`. For now it only displays: there is
//! no cursor, no typing and no scrolling yet, and it draws just the lines that fit in the
//! window.
//!
//! - `settings`: font size, line height, tab size. Constants until user settings exist.
//! - `platform`: what differs per operating system (the default monospace font).
//! - `display`: turning buffer lines into what is drawn (tab expansion), without any GPUI.

mod display;
mod editor;
mod platform;
pub mod settings;

pub use editor::Editor;
