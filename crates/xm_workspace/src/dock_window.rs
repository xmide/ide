//! A dock in a window of its own, for example on another screen (decision-69).
//!
//! The window belongs to the Workspace of the main window, which keeps the dock, its panels
//! and their views: they are the same ones in either window, so what a panel shows goes
//! with it. While a dock is out the main window does not draw it, and what shows the dock
//! there brings its window to the front instead. The dock goes back when its window is
//! closed, by the system's button or by the one in its tabs, and with the main window.
//!
//! The root of the window is a [`DockWindow`]: it draws the dock and nothing else, holds
//! the focus of its window and takes the dock's own commands: the bottom dock's menu and New
//! Terminal, and for the side dock what the Explorer, the search and the tests do. The
//! commands to run and debug are taken there as in any window. The
//! command palette opens in it, with what can be done there, and Close Window puts the dock
//! back. The side dock is drawn there without the
//! project switcher, which is of the main window.

use gpui::{
    AnyWindowHandle, App, Bounds, Context, Entity, FocusHandle, Focusable, SharedString, Window,
    WindowBounds, WindowOptions, div, point, prelude::*, px, size,
};
use xm_icons::Icon;

use crate::activity_bar::PanelDock;
use crate::detached_window::window_title_strip;
use crate::go_to_line::read_only_text;
use crate::icon_button::icon_button;
use crate::nowhere::is_keyboard_kept;
use crate::window_frame::frame_background;
use crate::{
    AddPictures, AttachToProcess, ChangeAgentOptions, ClearTestCoverage, CloseWindow,
    CopyAgentChat, DeleteEntry, DismissNewAgentVersion, FindInFiles, GoOnInTerminal,
    HideBottomPanel, Minimise, NewAgentChat, NewFile, NewFolder, NewTerminal, NextAgentChat,
    PreviousAgentChat, RefreshExplorer, RefreshTests, RenameEntry, ReplaceInFiles,
    RunTestsWithCoverage, ShowAgentConversation, ShowAgentUsage, ShowAgents, ShowBottomPanel,
    ShowSubagents, StartDebugging, StartDebuggingWith, StopAllAgents, StopWatchingTests,
    ToggleCommandPalette, ToggleExcludedFiles, UpdateAgent, WatchAllTests, Workspace, Zoom,
};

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
        // Where it is, to open there again with the folder.
        cx.observe_window_bounds(window, |this, window, cx| {
            let workspace = this.workspace.clone();
            workspace.update(cx, |workspace, cx| workspace.window_placed(window, cx));
        })
        .detach();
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
        let (title, drawn, menu, root) = workspace.update(cx, |workspace, cx| {
            let mut panels = workspace.panels_here(dock, cx).into_iter();
            let shown = workspace.dock_panels(dock).0.clone();
            let title = panels.find(|panel| Some(&panel.id) == shown.as_ref());
            let (drawn, menu) = match dock {
                PanelDock::Bottom => (
                    workspace.render_bottom_dock(window, cx),
                    workspace.render_bottom_dock_menu(cx),
                ),
                PanelDock::Side => (workspace.render_side_dock(window, cx), None),
                PanelDock::Secondary => (workspace.render_secondary_dock(window, cx), None),
            };
            let popup = workspace.render_palette_overlay(window, cx);
            // What runs is run and debugged from any window.
            let root = workspace.handle_run_commands(div(), cx);
            let root = Workspace::hear_user(root, cx);
            let text = read_only_text(window, cx).is_some();
            let root = workspace.handle_go_to_line(root, text, cx);
            let root = workspace.handle_provider_commands(root, cx);
            (
                title.map(|panel| panel.title),
                drawn,
                menu.or(popup.map(IntoElement::into_any_element)),
                root,
            )
        });
        // The system lists the window by this name.
        if self.title != title {
            window.set_window_title(title.as_ref().map_or("xmide", |title| title.as_ref()));
            self.title.clone_from(&title);
        }
        // What had the keyboard may be gone, as the field a file was named in: the keys go
        // on reaching what this window handles.
        if window.focused(cx).is_none() {
            self.focus_handle.focus(window);
        }
        // What the Workspace does with the window it is asked in, for this one.
        type Act = fn(&mut Workspace, &mut Window, &mut Context<Workspace>);
        fn on<A: gpui::Action>(
            root: gpui::Div,
            workspace: &Entity<Workspace>,
            act: Act,
        ) -> gpui::Div {
            let workspace = workspace.clone();
            root.on_action(move |_: &A, window, cx| {
                workspace.update(cx, |workspace, cx| act(workspace, window, cx))
            })
        }
        let (show, hide) = (workspace.clone(), workspace.clone());
        let (palette, own_focus) = (workspace.clone(), self.focus_handle.clone());
        let root = on::<StartDebugging>(root, &workspace, |it, w, cx| it.start_debugging(w, cx));
        let root =
            on::<StartDebuggingWith>(root, &workspace, |it, w, cx| it.start_debugging_with(w, cx));
        let root = on::<AttachToProcess>(root, &workspace, |it, w, cx| it.attach_to_process(w, cx));
        let root = root
            .track_focus(&self.focus_handle)
            .on_action(move |_: &ToggleCommandPalette, window, cx| {
                // Something has the keyboard, to get it back and to say what can be done.
                if window.focused(cx).is_none() {
                    own_focus.focus(window);
                }
                palette.update(cx, |it, cx| it.toggle_command_palette(window, cx))
            })
            .on_action(|_: &Minimise, window, _| window.minimize_window())
            .on_action(|_: &Zoom, window, _| window.zoom_window());
        // Closing its window is putting the dock back.
        let back = workspace.clone();
        let root = root.on_action(move |_: &CloseWindow, window, cx| {
            back.update(cx, |it, cx| it.put_dock_back(dock, window, cx))
        });
        let root = match dock {
            PanelDock::Bottom => {
                on::<NewTerminal>(root, &workspace, |it, w, cx| it.new_terminal(w, cx))
                    .on_action(move |action: &ShowBottomPanel, window, cx| {
                        show.update(cx, |it, cx| it.show_bottom_panel(&action.id, window, cx))
                    })
                    .on_action(move |action: &HideBottomPanel, window, cx| {
                        hide.update(cx, |it, cx| it.hide_bottom_panel(&action.id, window, cx))
                    })
            }
            // What the Explorer does, which the main window's root takes there.
            PanelDock::Side => {
                let root = on::<NewFile>(root, &workspace, |it, w, cx| {
                    it.start_new_entry(false, w, cx)
                });
                let root = on::<NewFolder>(root, &workspace, |it, w, cx| {
                    it.start_new_entry(true, w, cx)
                });
                let root = on::<RenameEntry>(root, &workspace, |it, w, cx| it.start_rename(w, cx));
                let root = on::<DeleteEntry>(root, &workspace, |it, w, cx| it.start_delete(w, cx));
                let root =
                    on::<RefreshExplorer>(root, &workspace, |it, _, cx| it.refresh_project(cx));
                // And its other panels: the search and the tests.
                let root = on::<FindInFiles>(root, &workspace, |it, w, cx| it.find_in_files(w, cx));
                let root =
                    on::<ReplaceInFiles>(root, &workspace, |it, w, cx| it.replace_in_files(w, cx));
                let root = on::<RefreshTests>(root, &workspace, |it, _, cx| it.refresh_tests(cx));
                let root = on::<RunTestsWithCoverage>(root, &workspace, |it, _, cx| {
                    it.run_tests_with_coverage(cx);
                });
                let root = on::<ClearTestCoverage>(root, &workspace, |it, _, cx| {
                    it.clear_test_coverage(cx);
                });
                let root =
                    on::<WatchAllTests>(root, &workspace, |it, _, cx| it.watch_all_tests(cx));
                let root = on::<StopWatchingTests>(root, &workspace, |it, _, cx| {
                    it.stop_watching_tests(cx);
                });
                on::<ToggleExcludedFiles>(root, &workspace, |it, _, cx| {
                    it.show_excluded_files = !it.show_excluded_files;
                    cx.notify();
                })
            }
            PanelDock::Secondary => {
                let root = on::<ShowAgents>(root, &workspace, |it, w, cx| it.show_agents(w, cx));
                let root = on::<ShowAgentUsage>(root, &workspace, |it, w, cx| {
                    it.show_agent_usage(w, cx);
                });
                let root = on::<UpdateAgent>(root, &workspace, |it, w, cx| {
                    it.update_agent_of_chat(w, cx);
                });
                let root = on::<DismissNewAgentVersion>(root, &workspace, |it, _, cx| {
                    it.dismiss_new_agent_version(cx);
                });
                let root = on::<ChangeAgentOptions>(root, &workspace, |it, w, cx| {
                    it.change_agent_options(w, cx);
                });
                let root = on::<AddPictures>(root, &workspace, |it, w, cx| it.add_pictures(w, cx));
                let root = on::<NextAgentChat>(root, &workspace, |it, w, cx| {
                    it.step_agent_chat(true, w, cx);
                });
                let root = on::<PreviousAgentChat>(root, &workspace, |it, w, cx| {
                    it.step_agent_chat(false, w, cx);
                });
                let root = on::<NewAgentChat>(root, &workspace, |it, w, cx| {
                    it.start_agent_chat(w, cx);
                });
                let root = on::<CopyAgentChat>(root, &workspace, |it, w, cx| {
                    it.copy_agent_chat(w, cx);
                });
                let root = on::<GoOnInTerminal>(root, &workspace, |it, _, cx| {
                    it.go_on_in_terminal(cx);
                });
                let root = on::<StopAllAgents>(root, &workspace, |it, _, cx| it.stop_agents(cx));
                let root = on::<ShowAgentConversation>(root, &workspace, |it, w, cx| {
                    it.show_agent_conversation(w, cx);
                });
                on::<ShowSubagents>(root, &workspace, |it, w, cx| it.show_subagents(w, cx))
            }
        };
        root.relative()
            .size_full()
            .flex()
            .flex_col()
            .bg(frame_background(&colors))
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

    /// Whether the dock is in a window of its own.
    pub(crate) fn is_dock_out(&self, dock: PanelDock) -> bool {
        self.dock_window(dock).is_some()
    }

    /// Whether the bottom dock is in a window of its own.
    pub fn is_bottom_dock_out(&self) -> bool {
        self.is_dock_out(PanelDock::Bottom)
    }

    /// What says how big a dock is and whether it is shown.
    fn dock_of(&mut self, dock: PanelDock) -> &mut crate::Dock {
        match dock {
            PanelDock::Side => &mut self.side_dock,
            PanelDock::Secondary => &mut self.secondary_dock,
            PanelDock::Bottom => &mut self.bottom_dock,
        }
    }

    /// Opens a dock in a window of its own, beside `window`, the main one, which draws it
    /// no longer. The user is in the new window.
    pub(crate) fn pop_out_dock(
        &mut self,
        dock: PanelDock,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.pop_out_dock_at(dock, None, window, cx);
    }

    /// [`Self::pop_out_dock`], with the window where it was the last time if `at` says.
    pub(crate) fn pop_out_dock_at(
        &mut self,
        dock: PanelDock,
        at: Option<&xm_project::WindowPlace>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.is_dock_out(dock) {
            return;
        }
        let from = window.bounds();
        // Wide and low for the one at the bottom, narrow and tall for those at the sides.
        let extent = match dock {
            PanelDock::Bottom => size(from.size.width.min(px(900.0)), px(360.0)),
            PanelDock::Side | PanelDock::Secondary => {
                size(px(360.0), from.size.height.min(px(700.0)))
            }
        };
        let origin = from.origin + point(px(56.0), from.size.height - extent.height - px(56.0));
        let beside = (WindowBounds::Windowed(Bounds::new(origin, extent)), None);
        let at = at.and_then(|at| crate::window_place::opening_at(at, cx));
        let (bounds, display_id) = at.unwrap_or(beside);
        let options = WindowOptions {
            window_bounds: Some(bounds),
            display_id,
            // Its strip is drawn here, in the theme, as that of the main window is.
            titlebar: Some(crate::title_bar_options("xmide")),
            window_min_size: Some(size(px(240.0), px(160.0))),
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
                    workspace.dock_of(dock).show();
                    workspace.window_placed(window, cx);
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

    /// Opens the bottom dock in a window of its own. See [`Self::pop_out_dock`].
    pub fn pop_out_bottom_dock(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.pop_out_dock(PanelDock::Bottom, window, cx);
    }

    /// Opens the side dock in a window of its own. See [`Self::pop_out_dock`].
    pub fn pop_out_side_dock(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.pop_out_dock(PanelDock::Side, window, cx);
    }

    /// Puts a dock back in the main window, at the size it had, and closes the window it
    /// was in, which may be `window`.
    pub(crate) fn put_dock_back(
        &mut self,
        dock: PanelDock,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(its) = self.dock_window(dock) else {
            return;
        };
        self.dock_window_closed(dock, cx);
        Self::remove_window(its, window, cx);
    }

    /// If `dock` is out of the main window: brings its window to the front, when this one
    /// is done. Returns whether it is out.
    pub(crate) fn front_dock_window(&self, dock: PanelDock, cx: &mut Context<Self>) -> bool {
        let Some(its) = self.dock_window(dock) else {
            return false;
        };
        cx.defer(move |cx| {
            let _ = its.update(cx, |_, window, _| window.activate_window());
        });
        true
    }

    /// The window of `dock` is closing, or about to be closed: the dock is of the main
    /// window again.
    fn dock_window_closed(&mut self, dock: PanelDock, cx: &mut Context<Self>) {
        let its = self.dock_window(dock);
        self.dock_windows.retain(|(other, _)| *other != dock);
        self.save_session(cx);
        // The palette asked from it goes with it.
        if self.palette_from.as_ref().map(|(window, _)| *window) == its
            && self.palette_from.take().is_some()
        {
            self.command_palette = None;
        }
        // What was open in it is of a window that goes.
        if dock == PanelDock::Bottom {
            self.bottom_dock_menu = None;
        }
        cx.notify();
    }

    /// Closes the windows the docks are in, with the main one, which is closing.
    pub(crate) fn close_dock_windows(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        for (_, its) in std::mem::take(&mut self.dock_windows) {
            Self::remove_window(its, window, cx);
        }
    }

    /// [`Self::in_dock_window`] of the bottom dock.
    pub(crate) fn in_bottom_dock_window(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
        then: impl FnOnce(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) -> bool {
        self.in_dock_window(PanelDock::Bottom, window, cx, then)
    }

    /// If `dock` is in another window than `window`: brings that window to the front, and
    /// there does `then`, when this window is done. Returns whether it is.
    pub(crate) fn in_dock_window(
        &self,
        dock: PanelDock,
        window: &Window,
        cx: &mut Context<Self>,
        then: impl FnOnce(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) -> bool {
        let its = self.dock_window(dock);
        let Some(its) = its.filter(|its| *its != window.window_handle()) else {
            return false;
        };
        let workspace = cx.entity();
        cx.defer(move |cx| {
            let is_kept = is_keyboard_kept(cx);
            let _ = its.update(cx, |_, window, cx| {
                workspace.update(cx, |workspace, cx| then(workspace, window, cx));
                if !is_kept {
                    window.activate_window();
                }
            });
        });
        true
    }

    /// The button of a dock that sends it out to a window of its own, or back from it.
    pub(crate) fn render_dock_window_button(
        &self,
        dock: PanelDock,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let colors = xm_theme::colors(cx);
        let (id, title, drawing) = match self.is_dock_out(dock) {
            false => ("dock-pop-out", "Open in a Window", Icon::ArrowUpFromDot),
            true => (
                "dock-back",
                "Put Back in the Main Window",
                Icon::ArrowDownToDot,
            ),
        };
        // Told apart by dock: several may be drawn in a window.
        let id = match dock {
            PanelDock::Bottom => id.to_string(),
            PanelDock::Side => format!("side-{id}"),
            PanelDock::Secondary => format!("secondary-{id}"),
        };
        let drawn = (px(22.0), drawing, px(15.0));
        icon_button(id.into(), title.into(), drawn, colors.text_muted)
            .cursor_pointer()
            .hover(move |button| button.bg(colors.border))
            .on_click(cx.listener(move |this, _, window, cx| {
                cx.stop_propagation();
                match this.is_dock_out(dock) {
                    false => this.pop_out_dock(dock, window, cx),
                    true => this.put_dock_back(dock, window, cx),
                }
            }))
    }
}
