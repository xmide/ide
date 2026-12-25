//! The themes that ship inside xmide, in the colours of decision-39.

use gpui::{Hsla, px, rgb, rgba};

use crate::{Appearance, SemanticColors, SyntaxColors, Theme, ThemeColors, ThemeSizes};

/// A colour written the usual way: `0xRRGGBB`.
fn hex(color: u32) -> Hsla {
    rgb(color).into()
}

/// One that lets through what is behind: `0xRRGGBBAA`.
fn hexa(color: u32) -> Hsla {
    rgba(color).into()
}

/// The sizes of both themes.
const SIZES: ThemeSizes = ThemeSizes {
    corner_radius: px(12.0),
    surface_margin: px(8.0),
    title_bar_height: px(44.0),
    rail_width: px(76.0),
    status_bar_height: px(24.0),
    row_height: px(22.0),
};

impl Theme {
    pub fn dark() -> Self {
        Self {
            name: "xmide Dark".into(),
            appearance: Appearance::Dark,
            colors: ThemeColors {
                text: hex(0xecebee),
                text_muted: hex(0xa6a8b0),
                border: hex(0x303238),
                accent: hex(0xf4b6c3),
                frame_start: hex(0x74061d),
                frame_end: hex(0x0b1b33),
                frame_text: hex(0xfbeef1),
                frame_text_muted: hex(0xdcc3cb),
                frame_selection_background: hexa(0xffffff33),
                frame_button_background: hexa(0xffffff1a),
                surface_border: hexa(0xffffff21),
                side_dock_background: hexa(0x0d0c1294),
                editor_background: hex(0x1b1c1f),
                editor_foreground: hex(0xecebee),
                editor_line_number: hex(0x82858f),
                editor_cursor: hex(0xecebee),
                editor_selection: hex(0x2c4468),
                tab_bar_background: hex(0x1b1c1f),
                bottom_dock_background: hex(0x1b1c1f),
                elevated_background: hex(0x292a30),
                elevated_border: hex(0x44464e),
                elevated_shadow: hexa(0x00000080),
                input_background: hexa(0x0000003d),
                list_selection_background: hexa(0xf4b6c31f),
                button_background: hex(0xf4b6c3),
                button_foreground: hex(0x3a0713),
                notification_info: hex(0x7cc9dc),
                notification_warning: hex(0xf0b34e),
                notification_error: hex(0xff8a80),
                breakpoint: hex(0xff5d5d),
                breakpoint_disabled: hex(0x7f828c),
                debug_stopped_line: hex(0xf0b34e),
                debug_chosen_frame_line: hex(0x63c882),
                debug_stopped_line_background: hexa(0xf0b34e2b),
                debug_chosen_frame_line_background: hexa(0x63c88224),
                test_passed: hex(0x63c882),
                test_failed: hex(0xff8a80),
                added_lines: hex(0x63c882),
                changed_lines: hex(0x5aa9e6),
                removed_lines: hex(0xff8a80),
                terminal_ansi: [
                    0x000000, 0xcd3131, 0x0dbc79, 0xe5e510, 0x2472c8, 0xbc3fbc, 0x11a8cd, 0xe5e5e5,
                    0x666666, 0xf14c4c, 0x23d18b, 0xf5f543, 0x3b8eea, 0xd670d6, 0x29b8db, 0xffffff,
                ]
                .map(hex),
                syntax: SyntaxColors {
                    comment: hex(0x8b909b),
                    keyword: hex(0xf59bb0),
                    string: hex(0xa5d39b),
                    number: hex(0xe08a5b),
                    constant: hex(0xe08a5b),
                    type_: hex(0x7cc9dc),
                    function: hex(0xebcb8b),
                    variable: hex(0xecebee),
                    property: hex(0xecebee),
                    operator: hex(0xecebee),
                    punctuation: hex(0xecebee),
                    attribute: hex(0xd0a8f2),
                },
                semantic: SemanticColors {
                    parameter: Some(hex(0xc3cdf5)),
                    namespace: Some(hex(0x9db7c2)),
                    macro_: Some(hex(0xe6ae5c)),
                    type_parameter: Some(hex(0xa3dcc8)),
                    readonly_variable: Some(hex(0xf0d9c0)),
                },
            },
            sizes: SIZES,
        }
    }

    pub fn light() -> Self {
        Self {
            name: "xmide Light".into(),
            appearance: Appearance::Light,
            colors: ThemeColors {
                text: hex(0x1f1d22),
                text_muted: hex(0x5d5b66),
                border: hex(0xe2e2e7),
                accent: hex(0xa8143a),
                frame_start: hex(0xece4e7),
                frame_end: hex(0xdfe4ec),
                frame_text: hex(0x2a1a20),
                frame_text_muted: hex(0x5a4a52),
                frame_selection_background: hexa(0xffffffb8),
                frame_button_background: hexa(0xffffff66),
                surface_border: hexa(0x3c0a1e29),
                side_dock_background: hexa(0xffffff8c),
                editor_background: hex(0xffffff),
                editor_foreground: hex(0x1f1d22),
                editor_line_number: hex(0x73717c),
                editor_cursor: hex(0x1f1d22),
                editor_selection: hex(0xc9dcf5),
                tab_bar_background: hex(0xffffff),
                bottom_dock_background: hex(0xffffff),
                elevated_background: hex(0xffffff),
                elevated_border: hex(0xd5d3da),
                elevated_shadow: hexa(0x3214283d),
                input_background: hexa(0x3c0a1e12),
                list_selection_background: hexa(0xa8143a1c),
                button_background: hex(0xa8143a),
                button_foreground: hex(0xffffff),
                notification_info: hex(0x0b667c),
                notification_warning: hex(0x8a5a00),
                notification_error: hex(0xb3261e),
                breakpoint: hex(0xd0342c),
                breakpoint_disabled: hex(0x777580),
                debug_stopped_line: hex(0x8a5a00),
                debug_chosen_frame_line: hex(0x1d7a3c),
                debug_stopped_line_background: hexa(0xffd34d66),
                debug_chosen_frame_line_background: hexa(0x63c88240),
                test_passed: hex(0x1d7a3c),
                test_failed: hex(0xb3261e),
                added_lines: hex(0x1d7a3c),
                changed_lines: hex(0x1f6fb5),
                removed_lines: hex(0xb3261e),
                terminal_ansi: [
                    0x000000, 0xcd3131, 0x00bc00, 0x949800, 0x0451a5, 0xbc05bc, 0x0598bc, 0x555555,
                    0x666666, 0xcd3131, 0x14ce14, 0xb5ba00, 0x0451a5, 0xbc05bc, 0x0598bc, 0xa5a5a5,
                ]
                .map(hex),
                syntax: SyntaxColors {
                    comment: hex(0x6a6d77),
                    keyword: hex(0xa8143a),
                    string: hex(0x2b6a2f),
                    number: hex(0xa2481a),
                    constant: hex(0xa2481a),
                    type_: hex(0x0b667c),
                    function: hex(0x7a4f00),
                    variable: hex(0x1f1d22),
                    property: hex(0x1f1d22),
                    operator: hex(0x1f1d22),
                    punctuation: hex(0x1f1d22),
                    attribute: hex(0x6b3fa8),
                },
                semantic: SemanticColors {
                    parameter: Some(hex(0x3b4a85)),
                    namespace: Some(hex(0x44626b)),
                    macro_: Some(hex(0x8f5a2a)),
                    type_parameter: Some(hex(0x1c6e55)),
                    readonly_variable: Some(hex(0x5e3a57)),
                },
            },
            sizes: SIZES,
        }
    }
}
