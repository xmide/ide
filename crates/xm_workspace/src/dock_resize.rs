//! Showing, hiding and resizing the docks.
//!
//! A drag starts with a mouse down on a dock's handle. The moves and the release are handled
//! on the root of the window (see `Workspace::render`), so the drag keeps working when the
//! pointer leaves the thin handle.
//!
//! Dragging a dock well below its minimum size hides it. Its handle stays, on the border of
//! the editor area where the dock was, and dragging it back out shows the dock again.

use gpui::{Context, Div, MouseButton, MouseDownEvent, MouseMoveEvent, Window, div, prelude::*};

use crate::{RESIZE_HANDLE_SIZE, Workspace};

/// Which dock a resize handle belongs to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum DockPosition {
    Side,
    Bottom,
    /// The secondary side dock, on the right.
    Secondary,
}

impl Workspace {
    pub fn toggle_side_dock(&mut self, cx: &mut Context<Self>) {
        self.side_dock.toggle();
        cx.notify();
    }

    pub fn toggle_bottom_dock(&mut self, cx: &mut Context<Self>) {
        self.bottom_dock.toggle();
        cx.notify();
    }

    /// Follows the mouse while a handle is held: the dock's edge goes where the pointer is,
    /// and the dock is hidden or shown as [`Dock::drag_to`](crate::Dock::drag_to) says.
    pub(crate) fn drag_resize(
        &mut self,
        event: &MouseMoveEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(position) = self.resizing else {
            return;
        };
        // The button was released outside the window, so no mouse-up reached us.
        if event.pressed_button != Some(MouseButton::Left) {
            self.resizing = None;
            cx.notify();
            return;
        }
        let sizes = xm_theme::sizes(cx);
        match position {
            // The side dock starts right after the activity bar.
            DockPosition::Side => self
                .side_dock
                .drag_to(event.position.x - sizes.activity_bar_width),
            // The bottom dock ends where the status bar begins.
            DockPosition::Bottom => {
                let dock_bottom = window.viewport_size().height - sizes.status_bar_height;
                self.bottom_dock.drag_to(dock_bottom - event.position.y);
            }
            // The secondary side dock ends at the right edge of the window.
            DockPosition::Secondary => {
                let dock_right = window.viewport_size().width;
                self.secondary_dock.drag_to(dock_right - event.position.x);
            }
        }
        cx.notify();
    }

    /// The strip to drag on a dock's inner edge. It is drawn whether the dock is visible or
    /// not: for a hidden dock it is all there is to take hold of.
    pub(crate) fn resize_handle(&self, position: DockPosition, cx: &mut Context<Self>) -> Div {
        let colors = xm_theme::colors(cx);
        let active = self.resizing == Some(position);
        let handle = div()
            .flex_none()
            .bg(if active { colors.accent } else { colors.border })
            .hover(|style| style.bg(colors.accent))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _: &MouseDownEvent, _window, cx| {
                    this.resizing = Some(position);
                    match position {
                        DockPosition::Side => this.side_dock.start_drag(),
                        DockPosition::Bottom => this.bottom_dock.start_drag(),
                        DockPosition::Secondary => this.secondary_dock.start_drag(),
                    }
                    cx.notify();
                }),
            );
        match position {
            DockPosition::Side | DockPosition::Secondary => {
                handle.w(RESIZE_HANDLE_SIZE).h_full().cursor_col_resize()
            }
            DockPosition::Bottom => handle.h(RESIZE_HANDLE_SIZE).w_full().cursor_row_resize(),
        }
    }
}
