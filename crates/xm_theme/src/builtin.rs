//! The themes that ship inside xmide.

use gpui::{Hsla, rgb};

use crate::{Appearance, SyntaxColors, Theme, ThemeColors};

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
                button_background: hex(0x0e639c),
                button_foreground: hex(0xffffff),
                notification_info: hex(0x3794ff),
                notification_warning: hex(0xcca700),
                notification_error: hex(0xf14c4c),
                breakpoint: hex(0xe51400),
                breakpoint_disabled: hex(0x848484),
                debug_stopped_line: hex(0xffcc00),
                debug_chosen_frame_line: hex(0x89d185),
                test_passed: hex(0x73c991),
                test_failed: hex(0xf14c4c),
                terminal_ansi: [
                    0x000000, 0xcd3131, 0x0dbc79, 0xe5e510, 0x2472c8, 0xbc3fbc, 0x11a8cd, 0xe5e5e5,
                    0x666666, 0xf14c4c, 0x23d18b, 0xf5f543, 0x3b8eea, 0xd670d6, 0x29b8db, 0xffffff,
                ]
                .map(hex),
                syntax: SyntaxColors {
                    comment: hex(0x6a9955),
                    keyword: hex(0x569cd6),
                    string: hex(0xce9178),
                    number: hex(0xb5cea8),
                    constant: hex(0x4fc1ff),
                    type_: hex(0x4ec9b0),
                    function: hex(0xdcdcaa),
                    variable: hex(0x9cdcfe),
                    property: hex(0x9cdcfe),
                    operator: hex(0xd4d4d4),
                    punctuation: hex(0xd4d4d4),
                    attribute: hex(0xc586c0),
                },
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
                button_background: hex(0x007acc),
                button_foreground: hex(0xffffff),
                notification_info: hex(0x1a85ff),
                notification_warning: hex(0xbf8803),
                notification_error: hex(0xe51400),
                breakpoint: hex(0xe51400),
                breakpoint_disabled: hex(0x848484),
                debug_stopped_line: hex(0xbf8803),
                debug_chosen_frame_line: hex(0x388a34),
                test_passed: hex(0x388a34),
                test_failed: hex(0xe51400),
                terminal_ansi: [
                    0x000000, 0xcd3131, 0x00bc00, 0x949800, 0x0451a5, 0xbc05bc, 0x0598bc, 0x555555,
                    0x666666, 0xcd3131, 0x14ce14, 0xb5ba00, 0x0451a5, 0xbc05bc, 0x0598bc, 0xa5a5a5,
                ]
                .map(hex),
                syntax: SyntaxColors {
                    comment: hex(0x008000),
                    keyword: hex(0x0000ff),
                    string: hex(0xa31515),
                    number: hex(0x098658),
                    constant: hex(0x0070c1),
                    type_: hex(0x267f99),
                    function: hex(0x795e26),
                    variable: hex(0x001080),
                    property: hex(0x001080),
                    operator: hex(0x1f1f1f),
                    punctuation: hex(0x1f1f1f),
                    attribute: hex(0xaf00db),
                },
            },
        }
    }
}
