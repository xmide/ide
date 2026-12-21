//! A dock in a window of its own, for example on another screen (decision-69).
//!
//! The window belongs to the Workspace of the main window, which keeps the dock, its panels
//! and their views: they are the same ones in either window, so what a panel shows goes
//! with it. While a dock is out the main window does not draw it, and what shows the dock
//! there brings its window to the front instead. The dock goes back when its window is
//! closed, by the system's button or by the one in its tabs, and with the main window.
//!
//! The root of the window is a [`DockWindow`]: it draws the dock and nothing else, holds
//! the focus of its window and takes the dock's own commands. Only the bottom dock goes out
//! so far.

use gpui::{
    AnyWindowHandle, App, Bounds, Context, Entity, FocusHandle, Focusable, SharedString, Window,
    WindowBounds, WindowOptions, div, point, prelude::*, px, size,
};
use xm_icons::Icon;

use crate::activity_bar::PanelDock;
use crate::detached_window::window_title_strip;
use crate::icon_button::icon_button;
use crate::{HideBottomPanel, Minimise, ShowBottomPanel, Workspace, Zoom};

/// What a dock's window draws. See the module.
pub struct DockWindow {
    workspace: Entity<Workspace>,
    dock: PanelDock,
    /// What the window is called, for the system: the panel shown, as told last.
    title: Option<SharedString>,
    /// Has the keyboard when nothing in the dock does.
    focus_handle: FocusHandle,
}

impl DockWindow {
    fn new(
        workspace: Entity<Workspace>,
        dock: PanelDock,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        // Which panel is shown, and what its tabs are, is the Workspace's to say.
        cx.observe(&workspace, |_, _, cx| cx.notify()).detach();
        let closing = workspace.downgrade();
        window.on_window_should_close(cx, move |_, cx| {
            let _ = closing.update(cx, |workspace, cx| workspace.dock_window_closed(dock, cx));
            true
        });
        Self {
            workspace,
            dock,
            title: None,
            focus_handle: cx.focus_handle(),
        }
    }
}

impl Focusable for DockWindow {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for DockWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = xm_theme::colors(cx);
        let workspace = self.workspace.clone();
        let dock = self.dock;
        let (title, drawn, menu) = workspace.update(cx, |workspace, cx| {
            let mut panels = workspace.panels_here(dock, cx).into_iter();
            let shown = workspace.active_bottom_panel().cloned();
            let title = panels.find(|panel| Some(&panel.id) == shown.as_ref());
            let drawn = workspace.render_bottom_dock(window, cx);
            let menu = workspace.render_bottom_dock_menu(cx);
            (title.map(|panel| panel.title), drawn, menu)
        });
        // The system lists the window by this name.
        if self.title != title {
            window.set_window_title(title.as_ref().map_or("xmide", |title| title.as_ref()));
            self.title.clone_from(&title);
        }
        let show = workspace.clone();
        let hide = workspace;
        div()
            .track_focus(&self.focus_handle)
            .on_action(move |action: &ShowBottomPanel, window, cx| {
                show.update(cx, |it, cx| it.show_bottom_panel(&action.id, window, cx))
            })
            .on_action(move |action: &HideBottomPanel, window, cx| {
                hide.update(cx, |it, cx| it.hide_bottom_panel(&action.id, window, cx))
            })
            .on_action(|_: &Minimise, window, _| window.minimize_window())
            .on_action(|_: &Zoom, window, _| window.zoom_window())
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .bg(colors.bottom_dock_background)
            .text_color(colors.text)
            .text_sm()
            .child(window_title_strip(title, cx).debug_selector(|| "dock-window-title".into()))
            .child(drawn.flex_1().min_h_0())
            .children(menu)
    }
}

impl Workspace {
    /// The window the dock is in while it is out of the main one.
    pub(crate) fn dock_window(&self, dock: PanelDock) -> Option<AnyWindowHandle> {
        let out = self.dock_windows.iter().find(|(other, _)| *other == dock);
        out.map(|(_, window)| *window)
    }

    /// Whether the bottom dock is in a window of its own.
    pub fn is_bottom_dock_out(&self) -> bool {
        self.dock_window(PanelDock::Bottom).is_some()
    }

    /// Opens the bottom dock in a window of its own, beside `window`, the main one, which
    /// draws it no longer. The user is in the new window.
    pub fn pop_out_bottom_dock(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let dock = PanelDock::Bottom;
        if self.dock_window(dock).is_some() {
            return;
        }
        let from = window.bounds();
        let extent = size(from.size.width.min(px(900.0)), px(360.0));
        let origin = from.origin + point(px(56.0), from.size.height - extent.height - px(56.0));
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds::new(origin, extent))),
            // Its strip is drawn here, in the theme, as that of the main window is.
            titlebar: Some(crate::title_bar_options("xmide")),
            window_min_size: Some(size(px(320.0), px(160.0))),
            ..Default::default()
        };
        // Once this is done: the root of the window asks this Workspace what to draw.
        let workspace = cx.entity();
        cx.defer(move |cx| {
            let opened = cx.open_window(options, |window, cx| {
                let its = window.window_handle();
                workspace.update(cx, |workspace, cx| {
                    workspace.dock_windows.push((dock, its));
                    // Hidden or not, it is asked for.
                    workspace.bottom_dock.show();
                    cx.notify();
                });
                let root = cx.new(|cx| DockWindow::new(workspace.clone(), dock, window, cx));
                root.read(cx).focus_handle.focus(window);
                window.activate_window();
                root
            });
            if let Err(error) = opened {
                eprintln!("xmide: cannot open a window for the dock: {error}");
            }
        });
    }

    /// Puts the bottom dock back in the main window, at the size it had, and closes the
    /// window it was in, which may be `window`.
    pub fn put_bottom_dock_back(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(its) = self.dock_window(PanelDock::Bottom) else {
            return;
        };
        self.dock_window_closed(PanelDock::Bottom, cx);
        Self::remove_window(its, window, cx);
    }

    /// The window of `dock` is closing, or about to be closed: the dock is of the main
    /// window again.
    fn dock_window_closed(&mut self, dock: PanelDock, cx: &mut Context<Self>) {
        self.dock_windows.retain(|(other, _)| *other != dock);
        // What was open in it is of a window that goes.
        self.bottom_dock_menu = None;
        cx.notify();
    }

    /// Closes the windows the docks are in, with the main one, which is closing.
    pub(crate) fn close_dock_windows(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        for (_, its) in std::mem::take(&mut self.dock_windows) {
            Self::remove_window(its, window, cx);
        }
    }

    /// If the bottom dock is in another window than `window`: brings that window to the
    /// front, and there does `then`, when this window is done. Returns whether it is.
    pub(crate) fn in_bottom_dock_window(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
        then: impl FnOnce(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) -> bool {
        let its = self.dock_window(PanelDock::Bottom);
        let Some(its) = its.filter(|its| *its != window.window_handle()) else {
            return false;
        };
        let workspace = cx.entity();
        cx.defer(move |cx| {
            let _ = its.update(cx, |_, window, cx| {
                workspace.update(cx, |workspace, cx| then(workspace, window, cx));
                window.activate_window();
            });
        });
        true
    }

    /// The button at the end of the bottom dock's tabs: out to a window of its own, or
    /// back from it.
    pub(crate) fn render_dock_window_button(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = xm_theme::colors(cx);
        let (id, title, drawing) = match self.is_bottom_dock_out() {
            false => ("dock-pop-out", "Open in a Window", Icon::ArrowUpFromDot),
            true => (
                "dock-back",
                "Put Back in the Main Window",
                Icon::ArrowDownToDot,
            ),
        };
        let drawn = (px(22.0), drawing, px(15.0));
        icon_button(id.into(), title.into(), drawn, colors.text_muted)
            .ml_auto()
            .cursor_pointer()
            .hover(move |button| button.bg(colors.border))
            .on_click(cx.listener(|this, _, window, cx| {
                cx.stop_propagation();
                match this.is_bottom_dock_out() {
                    false => this.pop_out_bottom_dock(window, cx),
                    true => this.put_bottom_dock_back(window, cx),
                }
            }))
    }
}
