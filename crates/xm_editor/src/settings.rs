//! Editor settings. Constants for now; they become user settings with profiles (M7).

use std::time::Duration;

use gpui::{Pixels, px};
use xm_text::Indentation;

/// Font the code is drawn in. Must be monospace: the editor relies on every character having
/// the same width.
pub const FONT_FAMILY: &str = crate::platform::DEFAULT_MONOSPACE_FONT;

pub const FONT_SIZE: Pixels = px(13.0);

/// Height of one line of code. Fixed in pixels so the gutter and the text stay aligned.
pub const LINE_HEIGHT: Pixels = px(20.0);

/// How long the cursor stays visible, then hidden, while it blinks. Also how long it stays
/// solid after the last cursor movement before blinking starts again.
pub const CURSOR_BLINK_INTERVAL: Duration = Duration::from_millis(500);

/// Number of columns between tab stops.
pub const TAB_SIZE: usize = 4;

/// The indentation of a text that does not tell its own: what the tab key writes.
pub const INDENTATION: Indentation = Indentation::Tab;
