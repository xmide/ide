//! The themes that ship inside xmide.

use gpui::{Hsla, rgb};

use crate::{Appearance, Theme, ThemeColors};

/// A colour written the usual way: `0xRRGGBB`.
fn hex(color: u32) -> Hsla {
    rgb(color).into()
}

impl Theme {
    pub fn dark() -> Self {
        Self {
            name: "xmide Dark".into(),
            appearance: Appearance::Dark,
            colors: ThemeColors {
                text: hex(0xcccccc),
                text_muted: hex(0x8a8a8a),
                border: hex(0x2b2b2b),
                accent: hex(0x007acc),
                title_bar_background: hex(0x2d2d2d),
                activity_bar_background: hex(0x333333),
                side_dock_background: hex(0x252526),
                editor_background: hex(0x1e1e1e),
                editor_foreground: hex(0xd4d4d4),
                editor_line_number: hex(0x858585),
                editor_cursor: hex(0xaeafad),
                editor_selection: hex(0x264f78),
                tab_bar_background: hex(0x252526),
                tab_active_background: hex(0x1e1e1e),
                bottom_dock_background: hex(0x181818),
                status_bar_background: hex(0x007acc),
                status_bar_text: hex(0xffffff),
                elevated_background: hex(0x252526),
                elevated_border: hex(0x454545),
                input_background: hex(0x3c3c3c),
                list_selection_background: hex(0x04395e),
            },
        }
    }

    pub fn light() -> Self {
        Self {
            name: "xmide Light".into(),
            appearance: Appearance::Light,
            colors: ThemeColors {
                text: hex(0x333333),
                text_muted: hex(0x717171),
                border: hex(0xd4d4d4),
                accent: hex(0x007acc),
                title_bar_background: hex(0xe8e8e8),
                activity_bar_background: hex(0xdddddd),
                side_dock_background: hex(0xf3f3f3),
                editor_background: hex(0xffffff),
                editor_foreground: hex(0x1f1f1f),
                editor_line_number: hex(0x8e8e8e),
                editor_cursor: hex(0x000000),
                editor_selection: hex(0xadd6ff),
                tab_bar_background: hex(0xececec),
                tab_active_background: hex(0xffffff),
                bottom_dock_background: hex(0xf8f8f8),
                status_bar_background: hex(0x007acc),
                status_bar_text: hex(0xffffff),
                elevated_background: hex(0xf3f3f3),
                elevated_border: hex(0xc8c8c8),
                input_background: hex(0xffffff),
                list_selection_background: hex(0xc4e0f9),
            },
        }
    }
}
