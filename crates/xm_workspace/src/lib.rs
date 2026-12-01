//! The xmide window shell: the frame every window shows around its content.
//!
//! ```text
//! +----+-----------+---------------------------+
//! | A  |           |                           |
//! | c  |   Side    |        Editor area        |
//! | t  |   dock    |                           |
//! | i  |           +---------------------------+
//! | v. |           |        Bottom dock        |
//! +----+-----------+---------------------------+
//! |                 Status bar                 |
//! +--------------------------------------------+
//! ```
//!
//! For now every region is a coloured placeholder with a label. Sizes and colours are
//! constants here until docks become resizable and themes exist.

use gpui::{Context, Div, Pixels, Window, div, prelude::*, px, rgb};

const ACTIVITY_BAR_WIDTH: Pixels = px(48.0);
const SIDE_DOCK_WIDTH: Pixels = px(260.0);
const BOTTOM_DOCK_HEIGHT: Pixels = px(200.0);
const STATUS_BAR_HEIGHT: Pixels = px(24.0);

const ACTIVITY_BAR_BG: u32 = 0x333333;
const SIDE_DOCK_BG: u32 = 0x252526;
const EDITOR_AREA_BG: u32 = 0x1e1e1e;
const BOTTOM_DOCK_BG: u32 = 0x181818;
const STATUS_BAR_BG: u32 = 0x007acc;
const TEXT_COLOR: u32 = 0xcccccc;

/// Root view of an xmide window.
pub struct Workspace;

impl Workspace {
    pub fn new(_cx: &mut Context<Self>) -> Self {
        Self
    }
}

impl Render for Workspace {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        // Right-hand column: the editor area takes the space the bottom dock leaves.
        let center = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .child(region("Editor area", EDITOR_AREA_BG).flex_1().min_h_0())
            .child(
                region("Bottom dock", BOTTOM_DOCK_BG)
                    .h(BOTTOM_DOCK_HEIGHT)
                    .flex_none(),
            );

        // Everything above the status bar, left to right.
        let body = div()
            .flex()
            .flex_row()
            .flex_1()
            .min_h_0()
            .child(
                region("", ACTIVITY_BAR_BG)
                    .w(ACTIVITY_BAR_WIDTH)
                    .flex_none(),
            )
            .child(
                region("Side dock", SIDE_DOCK_BG)
                    .w(SIDE_DOCK_WIDTH)
                    .flex_none(),
            )
            .child(center);

        div()
            .size_full()
            .flex()
            .flex_col()
            .text_color(rgb(TEXT_COLOR))
            .text_sm()
            .child(body)
            .child(
                region("Status bar", STATUS_BAR_BG)
                    .h(STATUS_BAR_HEIGHT)
                    .flex_none(),
            )
    }
}

/// A placeholder region: a filled box with its name centred. Content that does not fit is
/// clipped so a region never pushes its neighbours when the window gets small.
fn region(label: &'static str, background: u32) -> Div {
    div()
        .flex()
        .items_center()
        .justify_center()
        .overflow_hidden()
        .bg(rgb(background))
        .child(label)
}
