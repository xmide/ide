//! A window detached from the main one: tabs, and nothing else (decision-69).
//!
//! It is not a Workspace. It belongs to the Workspace of the window its first tab came from,
//! which keeps what is of the project: the open files and their documents, saving, the
//! language servers. So a file open in both windows is one document. What the window has of
//! its own is an [`EditorArea`], which the Workspace keeps beside that of its own window.
//!
//! The area the user is in is the one the Workspace has in `area`: the others wait in
//! `other_areas`. They change places when a pane of another window is made the active one,
//! by a press in it or by its window coming to the front, so whatever is done with "the
//! active pane" is done where the user is, and with the window they are in.
//!
//! The root of the window is a [`DetachedWindow`]: it draws the pane of its area, holds the
//! focus of its window and takes the Workspace's commands that can be used now, which are
//! given its own window.

use gpui::{
    AnyWindowHandle, App, Bounds, Context, Div, Entity, FocusHandle, Focusable, MouseButton,
    MouseDownEvent, MouseMoveEvent, MouseUpEvent, SharedString, Window, WindowBounds,
    WindowControlArea, WindowOptions, div, point, prelude::*, px, size,
};

use crate::editor_area::EditorArea;
use crate::window_frame::frame_background;
use crate::{Minimise, Pane, Workspace, Zoom, platform};

/// What a detached window draws. See the module.
pub struct DetachedWindow {
    workspace: Entity<Workspace>,
    /// What the window is called, for the system: its active tab, as told last.
    title: Option<SharedString>,
    /// Has the keyboard when nothing in the pane does.
    focus_handle: FocusHandle,
}

impl DetachedWindow {
    pub(crate) fn new(
        workspace: Entity<Workspace>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        // What is usable, and which pane is in use, is the Workspace's to say.
        cx.observe(&workspace, |_, _, cx| cx.notify()).detach();
        cx.observe_window_activation(window, |this, window, cx| {
            if window.is_window_active() {
                let workspace = this.workspace.clone();
                workspace.update(cx, |workspace, cx| workspace.window_activated(window, cx));
            }
        })
        .detach();
        // Where it is, to open there again with the folder.
        cx.observe_window_bounds(window, |this, window, cx| {
            let workspace = this.workspace.clone();
            workspace.update(cx, |workspace, cx| workspace.window_placed(window, cx));
        })
        .detach();
        let closing = workspace.downgrade();
        window.on_window_should_close(cx, move |window, cx| {
            let closing = closing.update(cx, |workspace, cx| {
                workspace.detached_window_should_close(window, cx)
            });
            closing.unwrap_or(true)
        });
        Self {
            workspace,
            title: None,
            focus_handle: cx.focus_handle(),
        }
    }
}

impl Focusable for DetachedWindow {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for DetachedWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = xm_theme::colors(cx);
        let its = window.window_handle();
        let (workspace, root_focus) = (self.workspace.clone(), self.focus_handle.clone());
        let (root, panes, title, popup, nowhere) = workspace.update(cx, |workspace, cx| {
            workspace.keep_keyboard_here(window, cx);
            let root = workspace.handle_usable_commands(div(), window, cx);
            let root = workspace.tab_drag_across_windows(root, cx);
            let root = Workspace::hear_user(root, cx);
            let root = root
                .on_mouse_move(cx.listener(|this, event: &MouseMoveEvent, window, cx| {
                    this.drag_in_window(event, window, cx)
                }))
                .on_mouse_up(
                    MouseButton::Left,
                    cx.listener(|this, _: &MouseUpEvent, window, cx| this.end_drags(window, cx)),
                );
            let area = workspace.areas().find(|area| area.window == its);
            let title = area.and_then(|area| area.pane.read(cx).active_title().cloned());
            let popup = workspace.render_palette_overlay(window, cx);
            let nowhere = workspace.render_nowhere(&root_focus, window, cx);
            let panes = workspace.render_panes(its, cx);
            (root, panes, title, popup, nowhere)
        });
        // The system lists the window by this name.
        if self.title != title {
            window.set_window_title(title.as_ref().map_or("xmide", |title| title.as_ref()));
            self.title.clone_from(&title);
        }
        let strip = window_title_strip(title, cx).debug_selector(|| "detached-title".into());
        root.track_focus(&self.focus_handle)
            .on_action(|_: &Minimise, window, _| window.minimize_window())
            .on_action(|_: &Zoom, window, _| window.zoom_window())
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .bg(colors.editor_background)
            .text_color(colors.text)
            .text_sm()
            .child(strip)
            .child(panes)
            .children(popup)
            .children(nowhere)
    }
}

/// The strip at the top of a window that is not the main one, which the system leaves to
/// us: the frame's colours and the window's title, and the window is moved by it.
pub(crate) fn window_title_strip(title: Option<SharedString>, cx: &App) -> Div {
    let colors = xm_theme::colors(cx);
    div()
        .h(xm_theme::sizes(cx).title_bar_height)
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .bg(frame_background(&colors))
        .text_color(colors.frame_text)
        .window_control_area(WindowControlArea::Drag)
        .on_mouse_down(
            MouseButton::Left,
            |event: &MouseDownEvent, window, _| match event.click_count {
                2 => window.titlebar_double_click(),
                _ => platform::start_window_move(window),
            },
        )
        .children(title)
}

impl Workspace {
    /// The area in use, then the others.
    pub(crate) fn areas(&self) -> impl Iterator<Item = &EditorArea> {
        std::iter::once(&self.area).chain(&self.other_areas)
    }

    /// The panes of every window of this Workspace, those of the one in use first.
    pub(crate) fn all_panes(&self) -> Vec<Entity<Pane>> {
        let panes = self.areas().flat_map(|area| &area.panes);
        panes.cloned().collect()
    }

    /// The area of this Workspace's own window.
    pub(crate) fn main_area(&self) -> &EditorArea {
        let main = self.areas().find(|area| !area.detached);
        main.expect("the main window has an area")
    }

    /// The area drawn in the window `its`.
    pub(crate) fn area_of_mut(&mut self, its: AnyWindowHandle) -> Option<&mut EditorArea> {
        let mut areas = std::iter::once(&mut self.area).chain(&mut self.other_areas);
        areas.find(|area| area.window == its)
    }

    /// The mouse moved in `window` with something held: a divider follows it.
    pub(crate) fn drag_in_window(
        &mut self,
        event: &MouseMoveEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let area = self.area_of_mut(window.window_handle());
        if area.is_some_and(|area| area.dragged_divider.is_some()) {
            self.window_activated(window, cx);
            self.drag_divider(event, cx);
        }
    }

    /// The mouse was let go in `window`: what was dragged there is no longer.
    pub(crate) fn end_drags(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(area) = self.area_of_mut(window.window_handle()) {
            // How big the parts are is remembered with the folder.
            if area.dragged_divider.take().is_some() {
                self.save_session(cx);
            }
        }
        if let Some(area) = self.area_of_mut(window.window_handle()) {
            // A drag that ended anywhere but on a pane.
            area.drop = None;
        }
        cx.notify();
    }

    /// How many windows are detached from this one.
    pub fn detached_window_count(&self) -> usize {
        self.areas().filter(|area| area.detached).count()
    }

    /// The window that draws `pane`.
    pub(crate) fn window_of_pane(&self, pane: &Entity<Pane>) -> Option<AnyWindowHandle> {
        let area = self.areas().find(|area| area.panes.contains(pane));
        area.map(|area| area.window)
    }

    /// A tab went from the window `left` to another, where the user is now. What had the
    /// keyboard in `left` may be the view that went, and keys and commands reach a window
    /// through what has the keyboard in it: it goes to the tab its pane shows now, or to
    /// the pane. The window does not come to the front. `window` is the one at hand.
    pub(crate) fn keep_keyboard_in(
        &self,
        left: Option<AnyWindowHandle>,
        window: &mut Window,
        cx: &App,
    ) {
        let Some(area) = self.areas().find(|area| Some(area.window) == left) else {
            // It went with its last tab.
            return;
        };
        if area.window == self.area.window {
            return;
        }
        self.give_keyboard(&area.pane, area.window, window, cx);
    }

    /// Gives the keyboard of the window `its` to what `pane`, which is drawn in it, shows.
    /// That window does not come to the front. `window` is the one at hand.
    pub(crate) fn give_keyboard(
        &self,
        pane: &Entity<Pane>,
        its: AnyWindowHandle,
        window: &mut Window,
        cx: &App,
    ) {
        let target = pane.read(cx).focus_target();
        if its == window.window_handle() {
            target.focus(window);
            return;
        }
        // Once this window is done with what it is doing.
        let later = cx.to_async().spawn(async move |cx| {
            let _ = its.update(cx, |_, window, _| target.focus(window));
        });
        later.detach();
    }

    /// `window`, one of this Workspace's, came to the front: the user is in its area.
    pub(crate) fn window_activated(&mut self, window: &Window, cx: &mut Context<Self>) {
        let its = window.window_handle();
        let pane = self.areas().find(|area| area.window == its);
        if let Some(pane) = pane.map(|area| area.pane.clone()) {
            self.activate_pane(&pane, cx);
        }
    }

    /// Whether Move Tab to New Window would do anything: there is a tab, and it is not
    /// alone in a detached window already.
    pub(crate) fn can_move_tab_to_new_window(&self, cx: &App) -> bool {
        self.can_detach_tab_of(&self.area.pane, cx)
    }

    /// The same of a tab of `pane`, whichever window it is in.
    fn can_detach_tab_of(&self, pane: &Entity<Pane>, cx: &App) -> bool {
        let tabs = |pane: &Entity<Pane>| pane.read(cx).tab_count();
        let Some(area) = self.areas().find(|area| area.panes.contains(pane)) else {
            return false;
        };
        let all: usize = area.panes.iter().map(tabs).sum();
        tabs(pane) > 0 && (all > 1 || !area.detached)
    }

    /// The Move Tab to New Window action: the active tab goes to a window of its own, which
    /// draws nothing else, and the user with it. It is the same tab, with its view.
    pub fn move_tab_to_new_window(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let source = self.area.pane.clone();
        if let Some(view) = source.read(cx).active_id() {
            self.detach_tab(source, view, None, window, cx);
        }
    }

    /// Opens a window of its own for the tab of `source` that shows `view`, if it is not
    /// alone in one already: with its strip under `at`, a place of the desktop, or beside
    /// `window`, the one it is dragged or sent from.
    pub(crate) fn detach_tab(
        &mut self,
        source: Entity<Pane>,
        view: gpui::EntityId,
        at: Option<gpui::Point<gpui::Pixels>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(index) = source.read(cx).index_of(view) else {
            return;
        };
        if !self.can_detach_tab_of(&source, cx) {
            return;
        }
        let title = source.read(cx).title(index).cloned().unwrap_or_default();
        // Smaller than the window it leaves: it has no docks.
        let from = window.bounds();
        let extent = size(
            from.size.width.min(px(900.0)),
            from.size.height.min(px(640.0)),
        );
        // On the screen of the place, or of the window it leaves.
        let at = at.map(|at| at - point(px(120.0), px(16.0)));
        let beside = from.origin + point(px(56.0), px(56.0));
        let own = window.display(cx).map(|screen| screen.id());
        let (display_id, origin) = match at.and_then(|at| platform::opening_at(at, cx)) {
            Some((screen, origin)) => (Some(screen), origin),
            None => (own, beside),
        };
        let bounds = Bounds::new(origin, extent);
        let options = WindowOptions {
            display_id,
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            // Its strip is drawn here, in the theme, as that of the main window is.
            titlebar: Some(crate::title_bar_options(title)),
            window_min_size: Some(size(px(320.0), px(200.0))),
            ..Default::default()
        };
        // Once this is done: the window's root and its pane are made by this Workspace.
        let workspace = cx.entity();
        cx.defer(move |cx| {
            let opened = cx.open_window(options, |window, cx| {
                let root = cx.new(|cx| DetachedWindow::new(workspace.clone(), window, cx));
                workspace.update(cx, |workspace, cx| {
                    workspace.adopt_tab(&source, view, window, cx)
                });
                root
            });
            if let Err(error) = opened {
                eprintln!("xmide: cannot open a window for the tab: {error}");
            }
        });
    }

    /// Gives `window`, just opened, an area with the tab of `source` that shows `view`.
    fn adopt_tab(
        &mut self,
        source: &Entity<Pane>,
        view: gpui::EntityId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let left = self.window_of_pane(source);
        let mut area = EditorArea::new(window, cx);
        area.detached = true;
        let pane = area.pane.clone();
        let taken = source.update(cx, |source, cx| {
            cx.notify();
            source.take_tab(source.index_of(view)?)
        });
        if let Some(taken) = taken {
            pane.update(cx, |pane, _| pane.add_tab(taken));
        }
        self.other_areas.push(area);
        self.window_placed(window, cx);
        // The pane it left may be empty: before the new one is the one in use.
        self.remove_empty_pane(source, window, cx);
        self.activate_pane(&pane, cx);
        self.focus_active_tab(window, cx);
        self.keep_keyboard_in(left, window, cx);
        window.activate_window();
        cx.notify();
    }

    /// If `pane`, which has no tab left, is the only pane of a detached window: closes that
    /// window and forgets its area. The user is then in the main window, which the caller
    /// gives the keyboard, if it is to have it.
    pub(crate) fn close_detached_window_of(
        &mut self,
        pane: &Entity<Pane>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let of_pane =
            |area: &EditorArea| area.detached && area.panes.len() == 1 && area.panes.contains(pane);
        if !self.areas().any(of_pane) {
            return false;
        }
        let main = self.main_area().pane.clone();
        self.activate_pane(&main, cx);
        let Some(at) = self.other_areas.iter().position(of_pane) else {
            return false;
        };
        let its = self.other_areas.remove(at).window;
        // What is asked in it goes with it.
        if self
            .question
            .as_ref()
            .is_some_and(|(it, _)| it.read(cx).window == its)
        {
            self.leave_question(cx);
        }
        self.forget_closed_tabs(cx);
        Self::remove_window(its, window, cx);
        cx.notify();
        true
    }

    /// Closes the window `its`, which may be `window`, the one that is being worked in.
    pub(crate) fn remove_window(its: AnyWindowHandle, window: &mut Window, cx: &mut App) {
        if its == window.window_handle() {
            window.remove_window();
        } else {
            // Another window: when this one is done, as it may be drawing.
            cx.defer(move |cx| {
                let _ = its.update(cx, |_, window, _| window.remove_window());
            });
        }
    }

    /// The system asks this when the user closes a detached window. Its tabs are closed as
    /// they are one by one, asking about unsaved changes; the window goes with the last
    /// one, so the answer here is always no.
    pub(crate) fn detached_window_should_close(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let its = window.window_handle();
        let Some(area) = self.areas().find(|area| area.window == its) else {
            return true;
        };
        let views: Vec<_> = area
            .panes
            .iter()
            .flat_map(|pane| {
                let pane = pane.read(cx);
                pane.ids().collect::<Vec<_>>()
            })
            .collect();
        if views.is_empty() {
            let pane = area.pane.clone();
            let closed = self.close_detached_window_of(&pane, window, cx);
            self.focus_active_tab(window, cx);
            return !closed;
        }
        cx.spawn_in(window, async move |workspace, cx| {
            for view in views {
                let closing = workspace.update_in(cx, |workspace, window, cx| {
                    workspace.close_tab_asking(view, window, cx)
                });
                // The user keeps one: the window stays, with what is left.
                let Ok(closing) = closing else {
                    return;
                };
                if !closing.await {
                    return;
                }
            }
        })
        .detach();
        false
    }

    /// Closes the windows detached from this one, which is closing. Their tabs have been
    /// asked about already, and come back with the folder.
    pub(crate) fn close_detached_windows(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.closing = true;
        self.leave_question(cx);
        let main = self.main_area().pane.clone();
        self.activate_pane(&main, cx);
        for area in std::mem::take(&mut self.other_areas) {
            Self::remove_window(area.window, window, cx);
        }
        self.close_dock_windows(window, cx);
    }
}
