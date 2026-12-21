//! Showing, hiding and resizing the docks.
//!
//! A drag starts with a mouse down on a dock's handle. The moves and the release are handled
//! on the root of the window (see `Workspace::render`), so the drag keeps working when the
//! pointer leaves the thin handle.
//!
//! Dragging a dock well below its minimum size hides it. Its handle stays, on the border of
//! the editor area where the dock was, and dragging it back out shows the dock again.

use gpui::{Context, Div, MouseButton, MouseDownEvent, MouseMoveEvent, Window, div, prelude::*};

use crate::window_frame::SURFACE_BORDER;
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
        // Out of the main window: it is shown by going to its own.
        if self.front_dock_window(crate::activity_bar::PanelDock::Side, cx) {
            return;
        }
        self.side_dock.toggle();
        cx.notify();
    }

    pub fn toggle_bottom_dock(&mut self, cx: &mut Context<Self>) {
        // Out of the main window: it is shown by going to its own.
        if self.front_dock_window(crate::activity_bar::PanelDock::Bottom, cx) {
            return;
        }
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
        let viewport = window.viewport_size();
        match position {
            // The side dock starts right after the rail.
            DockPosition::Side => {
                let dock_left = self.rail_width(cx) + SURFACE_BORDER;
                self.side_dock.drag_to(event.position.x - dock_left);
            }
            // The bottom dock ends where the status bar begins.
            DockPosition::Bottom => {
                let dock_bottom = viewport.height - sizes.status_bar_height - SURFACE_BORDER;
                self.bottom_dock.drag_to(dock_bottom - event.position.y);
            }
            // The secondary side dock ends at the margin, at the right of the window.
            DockPosition::Secondary => {
                let dock_right = viewport.width - sizes.surface_margin - SURFACE_BORDER;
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
        // It looks like what is beside it, with a thin line at the editor area while the dock
        // is there. Without it, the surface's own border is the line.
        let (shown, background) = match position {
            DockPosition::Side => (self.side_dock.is_visible(), colors.side_dock_background),
            DockPosition::Bottom => (
                self.bottom_dock.is_visible() || self.edit_preview.is_some(),
                colors.bottom_dock_background,
            ),
            DockPosition::Secondary => (
                self.secondary_dock.is_visible(),
                colors.bottom_dock_background,
            ),
        };
        let (background, line) = match (active, shown) {
            (true, _) => (colors.accent, colors.accent),
            (false, true) => (background, colors.border),
            // Part of the start screen, which lets the frame through.
            (false, false) if self.is_start_screen_shown(cx) => {
                (colors.side_dock_background, gpui::transparent_black())
            }
            (false, false) => (colors.editor_background, colors.editor_background),
        };
        let handle = div()
            .flex_none()
            .bg(background)
            .border_color(line)
            .hover(|style| style.bg(colors.accent).border_color(colors.accent))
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
        let across = |handle: Div| handle.w(RESIZE_HANDLE_SIZE).h_full().cursor_col_resize();
        match position {
            DockPosition::Side => across(handle).border_r_1(),
            DockPosition::Secondary => across(handle).border_l_1(),
            DockPosition::Bottom => handle
                .h(RESIZE_HANDLE_SIZE)
                .w_full()
                .border_t_1()
                .cursor_row_resize(),
        }
    }
}
