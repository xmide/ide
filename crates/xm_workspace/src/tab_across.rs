//! A tab dragged out of its window: to another window of the Workspace, or to one of its own.
//!
//! The mouse events of a drag go to the window it started in, wherever the pointer is. So
//! the root of that window hears the tab being dragged and let go, and where it lands is
//! found from the pointer's place on the screen and the bounds of the windows, the one in
//! front first. Over a pane of another window it lands as it would in its own: on the tabs
//! or the middle it joins that pane, near an edge it gets a pane split off on that side.
//! Over no window at all it gets a new one, there (decision-69). Over what is not a pane,
//! such as a side bar, it stays where it was.
//!
//! The places are those of the desktop, all the screens together: a window says where it is
//! on its own screen, so the place of that screen is added. See `platform.rs`.

use gpui::{
    AnyWindowHandle, App, Bounds, Context, Div, DragMoveEvent, MouseButton, MouseUpEvent, Pixels,
    Point, Window, point, prelude::*, size,
};

use crate::pane::DraggedTab;
use crate::pane_drop::{PaneDrop, drop_side};
use crate::tabs::EDITOR_TABS_HEIGHT;
use crate::{Pane, Workspace, platform};

/// Where a tab let go at a place on the screen lands.
enum Landing {
    /// In a pane of that window.
    Pane(AnyWindowHandle, PaneDrop),
    /// Over a window, but not over a pane of it.
    Window,
    /// Over none of the windows.
    Outside,
}

/// Whether `position`, as `window` gives it in a mouse event, is in the window.
fn is_inside(position: Point<Pixels>, window: &Window) -> bool {
    Bounds::new(Point::default(), window.bounds().size).contains(&position)
}

/// Where `window` is on the desktop.
fn on_desktop(window: &Window, cx: &App) -> Bounds<Pixels> {
    Bounds::new(platform::window_origin(window, cx), window.bounds().size)
}

impl Workspace {
    /// Makes `root`, which is around everything in a window, hear a tab dragged from it.
    pub(crate) fn tab_drag_across_windows(&self, root: Div, cx: &mut Context<Self>) -> Div {
        root.on_drag_move(
            cx.listener(|this, event: &DragMoveEvent<DraggedTab>, window, cx| {
                this.dragged_tab = Some(event.drag(cx).clone());
                this.show_landing(event.event.position, window, cx);
            }),
        )
        // In the window and out of it: the first is not heard under what covers the root.
        .capture_any_mouse_up(cx.listener(Self::let_go_of_tab))
        .on_mouse_up_out(MouseButton::Left, cx.listener(Self::let_go_of_tab))
    }

    /// Where a tab let go at `place` on the screen lands. `from` is the window at hand.
    fn landing(&self, place: Point<Pixels>, from: &Window, cx: &mut Context<Self>) -> Landing {
        let mut windows: Vec<_> = self.areas().map(|area| area.window).collect();
        if let Some(stack) = cx.window_stack() {
            windows.sort_by_key(|window| stack.iter().position(|other| other == window));
        }
        let its = from.window_handle();
        let found = windows.into_iter().find_map(|handle| {
            let bounds = match handle == its {
                true => on_desktop(from, cx),
                false => handle
                    .update(cx, |_, window, cx| on_desktop(window, cx))
                    .ok()?,
            };
            bounds
                .contains(&place)
                .then(|| (handle, place - bounds.origin))
        });
        let Some((handle, at)) = found else {
            return Landing::Outside;
        };
        let Some(area) = self.areas().find(|area| area.window == handle) else {
            return Landing::Window;
        };
        let (origin, extent) = (area.bounds.origin, area.bounds.size);
        for (pane, part) in area.group.layout() {
            let bounds = Bounds::new(
                origin + point(extent.width * part.left, extent.height * part.top),
                size(
                    extent.width * (part.right - part.left),
                    extent.height * (part.bottom - part.top),
                ),
            );
            if bounds.contains(&at) {
                let over_tabs = at.y < bounds.top() + EDITOR_TABS_HEIGHT;
                let side = drop_side(at, bounds).filter(|_| !over_tabs);
                return Landing::Pane(handle, PaneDrop { pane, side });
            }
        }
        Landing::Window
    }

    /// The tab dragged from `window` is at `position` there: the pane of another window it
    /// would land in shows it.
    fn show_landing(&mut self, position: Point<Pixels>, window: &Window, cx: &mut Context<Self>) {
        let place = platform::window_origin(window, cx) + position;
        let landing = match is_inside(position, window) {
            true => Landing::Window,
            false => self.landing(place, window, cx),
        };
        self.set_drop_in_other_windows(landing, window, cx);
    }

    /// Has the areas of the windows other than `window` show where `landing` is, or nothing.
    fn set_drop_in_other_windows(
        &mut self,
        landing: Landing,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let its = window.window_handle();
        let mut changed = false;
        let areas = std::iter::once(&mut self.area).chain(&mut self.other_areas);
        // Its own area hears the drag itself.
        for area in areas.filter(|area| area.window != its) {
            let drop = match landing {
                Landing::Pane(handle, drop) if handle == area.window => Some(drop),
                _ => None,
            };
            changed |= area.drop != drop;
            area.drop = drop;
        }
        if changed {
            cx.notify();
        }
    }

    /// The mouse was let go in `window`. With a tab dragged out of the window,
    /// the tab goes where it lands.
    fn let_go_of_tab(&mut self, event: &MouseUpEvent, window: &mut Window, cx: &mut Context<Self>) {
        let position = event.position;
        self.set_drop_in_other_windows(Landing::Window, window, cx);
        let tab = self.dragged_tab.take();
        let Some(tab) = tab.filter(|_| cx.has_active_drag() && !is_inside(position, window)) else {
            return;
        };
        let place = platform::window_origin(window, cx) + position;
        let pane_of = |this: &Self, id| {
            this.all_panes()
                .into_iter()
                .find(|pane: &gpui::Entity<Pane>| pane.entity_id() == id)
        };
        match self.landing(place, window, cx) {
            Landing::Window => {}
            Landing::Outside => {
                if let Some(source) = pane_of(self, tab.pane) {
                    self.detach_tab(source, tab.view, Some(place), window, cx);
                }
            }
            Landing::Pane(its, drop) => {
                let Some(target) = pane_of(self, drop.pane) else {
                    return;
                };
                // In the window it lands in, where its pane is listened to: once this
                // window is done.
                let workspace = cx.entity();
                cx.defer(move |cx| {
                    let _ = its.update(cx, |_, window, cx| {
                        workspace.update(cx, |workspace, cx| {
                            workspace.drop_tab(&tab, &target, None, drop.side, window, cx)
                        });
                        window.activate_window();
                    });
                });
            }
        }
    }
}
