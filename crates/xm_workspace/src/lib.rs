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
//! Every region is still a coloured placeholder with a label. The two docks can be resized by
//! dragging the thin handle on their inner edge, and hidden or shown again.

mod dock;

pub use dock::{Dock, DockLimits};

use gpui::{
    Context, Div, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, Window, div,
    prelude::*, px, rgb,
};

const ACTIVITY_BAR_WIDTH: Pixels = px(48.0);
const STATUS_BAR_HEIGHT: Pixels = px(24.0);
/// Thickness of the strip the user grabs to resize a dock.
const RESIZE_HANDLE_SIZE: Pixels = px(4.0);
/// Space always left to the editor area, whatever the docks ask for.
const EDITOR_AREA_MIN_WIDTH: Pixels = px(200.0);
const EDITOR_AREA_MIN_HEIGHT: Pixels = px(100.0);

const SIDE_DOCK_WIDTH: Pixels = px(260.0);
const SIDE_DOCK_LIMITS: DockLimits = DockLimits {
    min: px(160.0),
    max: px(600.0),
};
const BOTTOM_DOCK_HEIGHT: Pixels = px(200.0);
const BOTTOM_DOCK_LIMITS: DockLimits = DockLimits {
    min: px(80.0),
    max: px(500.0),
};

const ACTIVITY_BAR_BG: u32 = 0x333333;
const SIDE_DOCK_BG: u32 = 0x252526;
const EDITOR_AREA_BG: u32 = 0x1e1e1e;
const BOTTOM_DOCK_BG: u32 = 0x181818;
const STATUS_BAR_BG: u32 = 0x007acc;
const RESIZE_HANDLE_BG: u32 = 0x2b2b2b;
const RESIZE_HANDLE_ACTIVE_BG: u32 = 0x007acc;
const TEXT_COLOR: u32 = 0xcccccc;

/// Which dock a resize handle belongs to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum DockPosition {
    Side,
    Bottom,
}

/// Root view of an xmide window.
pub struct Workspace {
    side_dock: Dock,
    bottom_dock: Dock,
    /// The dock being resized, from mouse down on its handle until the button is released.
    resizing: Option<DockPosition>,
}

impl Workspace {
    pub fn new(_cx: &mut Context<Self>) -> Self {
        Self {
            side_dock: Dock::new(SIDE_DOCK_WIDTH, SIDE_DOCK_LIMITS),
            bottom_dock: Dock::new(BOTTOM_DOCK_HEIGHT, BOTTOM_DOCK_LIMITS),
            resizing: None,
        }
    }

    pub fn toggle_side_dock(&mut self, cx: &mut Context<Self>) {
        self.side_dock.toggle();
        cx.notify();
    }

    pub fn toggle_bottom_dock(&mut self, cx: &mut Context<Self>) {
        self.bottom_dock.toggle();
        cx.notify();
    }

    /// Follows the mouse while a handle is held: the dock's edge goes where the pointer is.
    fn drag_resize(&mut self, event: &MouseMoveEvent, window: &mut Window, cx: &mut Context<Self>) {
        let Some(position) = self.resizing else {
            return;
        };
        // The button was released outside the window, so no mouse-up reached us.
        if event.pressed_button != Some(MouseButton::Left) {
            self.resizing = None;
            cx.notify();
            return;
        }
        match position {
            // The side dock starts right after the activity bar.
            DockPosition::Side => self.side_dock.resize(event.position.x - ACTIVITY_BAR_WIDTH),
            // The bottom dock ends where the status bar begins.
            DockPosition::Bottom => {
                let dock_bottom = window.viewport_size().height - STATUS_BAR_HEIGHT;
                self.bottom_dock.resize(dock_bottom - event.position.y);
            }
        }
        cx.notify();
    }

    fn resize_handle(&self, position: DockPosition, cx: &mut Context<Self>) -> Div {
        let active = self.resizing == Some(position);
        let handle = div()
            .flex_none()
            .bg(rgb(if active {
                RESIZE_HANDLE_ACTIVE_BG
            } else {
                RESIZE_HANDLE_BG
            }))
            .hover(|style| style.bg(rgb(RESIZE_HANDLE_ACTIVE_BG)))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _: &MouseDownEvent, _window, cx| {
                    this.resizing = Some(position);
                    cx.notify();
                }),
            );
        match position {
            DockPosition::Side => handle.w(RESIZE_HANDLE_SIZE).h_full().cursor_col_resize(),
            DockPosition::Bottom => handle.h(RESIZE_HANDLE_SIZE).w_full().cursor_row_resize(),
        }
    }
}

impl Render for Workspace {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let viewport = window.viewport_size();

        // Right-hand column: the editor area takes the space the bottom dock leaves.
        let mut center = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .child(region("Editor area", EDITOR_AREA_BG).flex_1().min_h_0());
        if self.bottom_dock.is_visible() {
            let available = viewport.height - STATUS_BAR_HEIGHT - EDITOR_AREA_MIN_HEIGHT;
            center = center
                .child(self.resize_handle(DockPosition::Bottom, cx))
                .child(
                    region("Bottom dock", BOTTOM_DOCK_BG)
                        .h(self.bottom_dock.size_within(available))
                        .flex_none(),
                );
        }

        // Everything above the status bar, left to right.
        // Temporary: clicking the activity bar toggles the side dock, until actions exist.
        let mut body = div().flex().flex_row().flex_1().min_h_0().child(
            region("", ACTIVITY_BAR_BG)
                .w(ACTIVITY_BAR_WIDTH)
                .flex_none()
                .cursor_pointer()
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _: &MouseDownEvent, _window, cx| this.toggle_side_dock(cx)),
                ),
        );
        if self.side_dock.is_visible() {
            let available = viewport.width - ACTIVITY_BAR_WIDTH - EDITOR_AREA_MIN_WIDTH;
            body = body
                .child(
                    region("Side dock", SIDE_DOCK_BG)
                        .w(self.side_dock.size_within(available))
                        .flex_none(),
                )
                .child(self.resize_handle(DockPosition::Side, cx));
        }
        let body = body.child(center);

        // Temporary: clicking the status bar toggles the bottom dock, until actions exist.
        let status_bar = region("Status bar", STATUS_BAR_BG)
            .h(STATUS_BAR_HEIGHT)
            .flex_none()
            .cursor_pointer()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _: &MouseDownEvent, _window, cx| this.toggle_bottom_dock(cx)),
            );

        // Mouse moves and releases are handled on the root, so a drag keeps working when the
        // pointer leaves the thin handle.
        div()
            .size_full()
            .flex()
            .flex_col()
            .text_color(rgb(TEXT_COLOR))
            .text_sm()
            .on_mouse_move(cx.listener(Self::drag_resize))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _: &MouseUpEvent, _window, cx| {
                    this.resizing = None;
                    cx.notify();
                }),
            )
            .child(body)
            .child(status_bar)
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
