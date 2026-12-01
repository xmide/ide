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
//! The side and bottom docks are still placeholders with a label. The activity bar and the
//! status bar draw what is registered in [`SidePanelRegistry`] and [`StatusBarRegistry`].
//! All colours come from the active theme (`xm_theme`). The two docks can be resized by
//! dragging the thin handle on their inner edge, and hidden or shown again with the
//! [`ToggleSideDock`] and [`ToggleBottomDock`] actions. [`ToggleCommandPalette`] shows the
//! command palette on top of everything.

mod command_palette;
mod contributions;
mod dock;
mod fuzzy;
mod pane;

pub use command_palette::{CommandPalette, PaletteEvent};
pub use contributions::{
    DuplicateId, SidePanel, SidePanelRegistry, StatusAlignment, StatusBarRegistry, StatusItem,
};
pub use dock::{Dock, DockLimits};
pub use pane::Pane;

use gpui::{
    Context, Div, Entity, FocusHandle, Hsla, MouseButton, MouseDownEvent, MouseMoveEvent,
    MouseUpEvent, Pixels, SharedString, Subscription, Window, actions, div, prelude::*, px,
};
use xm_actions::{ActionRegistry, DuplicateActionId};

actions!(
    workspace,
    [
        ToggleSideDock,
        ToggleBottomDock,
        ToggleCommandPalette,
        NewTab,
        CloseActiveTab,
        ActivateNextTab,
        ActivatePreviousTab
    ]
);

/// Adds the workspace's actions to the registry, under their stable ids.
pub fn register_actions(registry: &mut ActionRegistry) -> Result<(), DuplicateActionId> {
    registry.register(
        "workspace.toggle_side_dock",
        "Toggle Side Bar",
        ToggleSideDock,
    )?;
    registry.register(
        "workspace.toggle_bottom_dock",
        "Toggle Panel",
        ToggleBottomDock,
    )?;
    registry.register(
        "workspace.toggle_command_palette",
        "Show Command Palette",
        ToggleCommandPalette,
    )?;
    registry.register("workspace.new_tab", "New Tab", NewTab)?;
    registry.register("workspace.close_active_tab", "Close Tab", CloseActiveTab)?;
    registry.register("workspace.activate_next_tab", "Next Tab", ActivateNextTab)?;
    registry.register(
        "workspace.activate_previous_tab",
        "Previous Tab",
        ActivatePreviousTab,
    )
}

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
    /// Keyboard focus of the window while nothing more specific has it. Key bindings only
    /// reach the action handlers of the focused element and its ancestors.
    focus_handle: FocusHandle,
    /// The command palette while it is open, with the subscription to its events. Dropping
    /// the subscription stops listening, so both are kept and cleared together.
    command_palette: Option<(Entity<CommandPalette>, Subscription)>,
    /// The tabs in the editor area.
    pane: Entity<Pane>,
    /// Id of the panel the side dock shows. `None` when no panel is registered.
    active_panel: Option<SharedString>,
}

impl Workspace {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let focus_handle = cx.focus_handle();
        focus_handle.focus(window);
        Self {
            focus_handle,
            side_dock: Dock::new(SIDE_DOCK_WIDTH, SIDE_DOCK_LIMITS),
            bottom_dock: Dock::new(BOTTOM_DOCK_HEIGHT, BOTTOM_DOCK_LIMITS),
            resizing: None,
            command_palette: None,
            // Start on the first registered panel.
            active_panel: cx
                .try_global::<SidePanelRegistry>()
                .and_then(|panels| panels.iter().next())
                .map(|panel| panel.id.clone()),
            pane: cx.new(|_| {
                // Start with one tab so the window is not empty.
                let mut pane = Pane::new();
                pane.open_untitled_tab();
                pane
            }),
        }
    }

    pub fn active_panel(&self) -> Option<&SharedString> {
        self.active_panel.as_ref()
    }

    /// What a click on an activity bar entry does: show that panel, or, if it is already the
    /// one on screen, hide the side dock.
    pub fn select_panel(&mut self, id: &SharedString, cx: &mut Context<Self>) {
        if self.side_dock.is_visible() && self.active_panel.as_ref() == Some(id) {
            self.side_dock.toggle();
        } else {
            self.active_panel = Some(id.clone());
            self.side_dock.show();
        }
        cx.notify();
    }

    /// One square per registered panel, top to bottom.
    fn render_activity_bar(&self, cx: &mut Context<Self>) -> Div {
        let colors = xm_theme::colors(cx);
        let panels: Vec<SidePanel> = cx
            .try_global::<SidePanelRegistry>()
            .map(|registry| registry.iter().cloned().collect())
            .unwrap_or_default();

        let entries = panels.into_iter().map(|panel| {
            // An entry looks active only while its panel is actually on screen.
            let is_active =
                self.side_dock.is_visible() && self.active_panel.as_ref() == Some(&panel.id);
            div()
                .size(ACTIVITY_BAR_WIDTH)
                .flex()
                .items_center()
                .justify_center()
                .cursor_pointer()
                .border_l_2()
                .border_color(if is_active {
                    colors.accent
                } else {
                    colors.activity_bar_background
                })
                .when(!is_active, |this| {
                    this.text_color(colors.text_muted)
                        .hover(|style| style.text_color(colors.text))
                })
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _: &MouseDownEvent, _window, cx| {
                        this.select_panel(&panel.id, cx)
                    }),
                )
                .child(panel.icon)
        });

        div()
            .w(ACTIVITY_BAR_WIDTH)
            .flex_none()
            .flex()
            .flex_col()
            .overflow_hidden()
            .bg(colors.activity_bar_background)
            .children(entries)
    }

    /// Registered items: left ones from the left edge, right ones up to the right edge.
    fn render_status_bar(&self, cx: &mut Context<Self>) -> Div {
        let colors = xm_theme::colors(cx);
        let side = |alignment| {
            let items: Vec<SharedString> = cx
                .try_global::<StatusBarRegistry>()
                .map(|registry| {
                    registry
                        .aligned(alignment)
                        .map(|item| item.text.clone())
                        .collect()
                })
                .unwrap_or_default();
            div().flex().items_center().gap_4().children(items)
        };

        div()
            .h(STATUS_BAR_HEIGHT)
            .flex_none()
            .flex()
            .items_center()
            .justify_between()
            .px_3()
            .overflow_hidden()
            .text_xs()
            .bg(colors.status_bar_background)
            .text_color(colors.status_bar_text)
            .child(side(StatusAlignment::Left))
            .child(side(StatusAlignment::Right))
    }

    /// Changes the pane and redraws it. The tab actions all go through here.
    fn update_pane(&mut self, cx: &mut Context<Self>, change: impl FnOnce(&mut Pane)) {
        self.pane.update(cx, |pane, cx| {
            change(pane);
            cx.notify();
        });
    }

    pub fn toggle_command_palette(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.command_palette.is_some() {
            self.close_command_palette(window, cx);
            return;
        }
        let palette = cx.new(|cx| CommandPalette::new(window, cx));
        let subscription = cx.subscribe_in(&palette, window, Self::on_palette_event);
        self.command_palette = Some((palette, subscription));
        cx.notify();
    }

    fn close_command_palette(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.command_palette = None;
        // The palette had the keyboard focus; take it back.
        self.focus_handle.focus(window);
        cx.notify();
    }

    fn on_palette_event(
        &mut self,
        _palette: &Entity<CommandPalette>,
        event: &PaletteEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.close_command_palette(window, cx);
        if let PaletteEvent::Confirmed(action_id) = event
            && let Some(registry) = cx.try_global::<ActionRegistry>()
            && let Some(entry) = registry.get(action_id)
        {
            // Dispatched like a key binding would: to whatever has the focus now.
            window.dispatch_action(entry.build(), cx);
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
        let colors = xm_theme::colors(cx);

        // Right-hand column: the editor area takes the space the bottom dock leaves.
        let mut center = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .child(div().flex_1().min_h_0().child(self.pane.clone()));
        if self.bottom_dock.is_visible() {
            let available = viewport.height - STATUS_BAR_HEIGHT - EDITOR_AREA_MIN_HEIGHT;
            center = center
                .child(self.resize_handle(DockPosition::Bottom, cx))
                .child(
                    region("Bottom dock", colors.bottom_dock_background)
                        .h(self.bottom_dock.size_within(available))
                        .flex_none(),
                );
        }

        // Everything above the status bar, left to right.
        let mut body = div()
            .flex()
            .flex_row()
            .flex_1()
            .min_h_0()
            .child(self.render_activity_bar(cx));
        if self.side_dock.is_visible() {
            let available = viewport.width - ACTIVITY_BAR_WIDTH - EDITOR_AREA_MIN_WIDTH;
            // Panels have no content yet: show the title of the active one.
            let panel_title = self
                .active_panel
                .as_ref()
                .and_then(|id| cx.try_global::<SidePanelRegistry>()?.get(id))
                .map(|panel| panel.title.clone())
                .unwrap_or_else(|| "No panel".into());
            body = body
                .child(
                    region(panel_title, colors.side_dock_background)
                        .w(self.side_dock.size_within(available))
                        .flex_none(),
                )
                .child(self.resize_handle(DockPosition::Side, cx));
        }
        let body = body.child(center);

        let status_bar = self.render_status_bar(cx);

        // Mouse moves and releases are handled on the root, so a drag keeps working when the
        // pointer leaves the thin handle. Actions are handled here too: the root holds the
        // focus, so key bindings find these handlers.
        div()
            .track_focus(&self.focus_handle)
            .on_action(
                cx.listener(|this, _: &ToggleSideDock, _window, cx| this.toggle_side_dock(cx)),
            )
            .on_action(
                cx.listener(|this, _: &ToggleBottomDock, _window, cx| this.toggle_bottom_dock(cx)),
            )
            .on_action(cx.listener(|this, _: &ToggleCommandPalette, window, cx| {
                this.toggle_command_palette(window, cx)
            }))
            .on_action(cx.listener(|this, _: &NewTab, _window, cx| {
                this.update_pane(cx, Pane::open_untitled_tab)
            }))
            .on_action(cx.listener(|this, _: &CloseActiveTab, _window, cx| {
                this.update_pane(cx, Pane::close_active_tab)
            }))
            .on_action(cx.listener(|this, _: &ActivateNextTab, _window, cx| {
                this.update_pane(cx, Pane::activate_next_tab)
            }))
            .on_action(cx.listener(|this, _: &ActivatePreviousTab, _window, cx| {
                this.update_pane(cx, Pane::activate_previous_tab)
            }))
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .text_color(colors.text)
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
            .children(self.command_palette.as_ref().map(|(palette, _)| {
                // A layer over the whole window: it keeps clicks away from what is behind,
                // and a click outside the palette closes it.
                div()
                    .absolute()
                    .top_0()
                    .left_0()
                    .size_full()
                    .flex()
                    .justify_center()
                    .items_start()
                    .pt(px(60.0))
                    .occlude()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _: &MouseDownEvent, window, cx| {
                            this.close_command_palette(window, cx)
                        }),
                    )
                    .child(
                        div()
                            .on_mouse_down(MouseButton::Left, |_, _window, cx| {
                                cx.stop_propagation()
                            })
                            .child(palette.clone()),
                    )
            }))
    }
}

/// A placeholder region: a filled box with its name centred. Content that does not fit is
/// clipped so a region never pushes its neighbours when the window gets small.
fn region(label: impl Into<SharedString>, background: Hsla) -> Div {
    div()
        .flex()
        .items_center()
        .justify_center()
        .overflow_hidden()
        .bg(background)
        .child(label.into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::TestAppContext;
    use xm_actions::Keymap;

    /// Sets up actions and keys the way the binary does, and opens a workspace window.
    fn open_workspace(
        cx: &mut TestAppContext,
    ) -> (Entity<Workspace>, &mut gpui::VisualTestContext) {
        cx.update(|cx| {
            xm_theme::init(cx);
            let mut registry = ActionRegistry::new();
            register_actions(&mut registry).unwrap();
            xm_theme::register_actions(&mut registry).unwrap();
            let keymap = Keymap::new()
                .bind("cmd-b", "workspace.toggle_side_dock")
                .bind("cmd-j", "workspace.toggle_bottom_dock")
                .bind("cmd-shift-p", "workspace.toggle_command_palette")
                .bind("cmd-n", "workspace.new_tab")
                .bind("cmd-w", "workspace.close_active_tab")
                .bind("ctrl-tab", "workspace.activate_next_tab")
                .bind("ctrl-shift-tab", "workspace.activate_previous_tab");
            keymap.install(&registry, cx).unwrap();
            cx.set_global(registry);
            cx.set_global(keymap);

            let mut panels = SidePanelRegistry::default();
            panels.register("explorer", "Explorer", "E").unwrap();
            panels.register("search", "Search", "S").unwrap();
            cx.set_global(panels);
        });
        cx.add_window_view(Workspace::new)
    }

    #[gpui::test]
    fn command_palette_filters_and_runs_an_action(cx: &mut TestAppContext) {
        let (workspace, cx) = open_workspace(cx);
        let is_open = |workspace: &Workspace| workspace.command_palette.is_some();

        cx.simulate_keystrokes("cmd-shift-p");
        workspace.read_with(cx, |workspace, _| assert!(is_open(workspace)));

        // "panel" only matches "Toggle Panel"; Enter runs it and closes the palette.
        cx.simulate_input("panel");
        cx.simulate_keystrokes("enter");
        workspace.read_with(cx, |workspace, _| {
            assert!(!is_open(workspace));
            assert!(!workspace.bottom_dock.is_visible());
            assert!(workspace.side_dock.is_visible());
        });

        // Keys still reach the workspace after the palette gave the focus back.
        cx.simulate_keystrokes("cmd-j");
        workspace.read_with(cx, |workspace, _| {
            assert!(workspace.bottom_dock.is_visible())
        });
    }

    /// An action handled by the application, not by the workspace, still runs from the palette.
    #[gpui::test]
    fn command_palette_switches_the_theme(cx: &mut TestAppContext) {
        let (_workspace, cx) = open_workspace(cx);
        let appearance =
            |cx: &mut gpui::VisualTestContext| cx.update(|_, cx| xm_theme::theme(cx).appearance);
        assert_eq!(appearance(cx), xm_theme::Appearance::Dark);

        cx.simulate_keystrokes("cmd-shift-p");
        cx.simulate_input("theme");
        cx.simulate_keystrokes("enter");
        assert_eq!(appearance(cx), xm_theme::Appearance::Light);
    }

    #[gpui::test]
    fn command_palette_closes_with_escape_without_running_anything(cx: &mut TestAppContext) {
        let (workspace, cx) = open_workspace(cx);

        cx.simulate_keystrokes("cmd-shift-p");
        cx.simulate_keystrokes("down escape");
        workspace.read_with(cx, |workspace, _| {
            assert!(workspace.command_palette.is_none());
            assert!(workspace.side_dock.is_visible() && workspace.bottom_dock.is_visible());
        });
    }

    #[gpui::test]
    fn selecting_a_panel_switches_it_or_toggles_the_dock(cx: &mut TestAppContext) {
        let (workspace, cx) = open_workspace(cx);
        // (id of the active panel, whether the side dock is visible)
        let state = |cx: &mut gpui::VisualTestContext| {
            workspace.read_with(cx, |workspace, _| {
                (
                    workspace.active_panel().map(|id| id.to_string()),
                    workspace.side_dock.is_visible(),
                )
            })
        };
        let select = |id: &'static str, cx: &mut gpui::VisualTestContext| {
            workspace.update(cx, |workspace, cx| workspace.select_panel(&id.into(), cx));
        };
        // The first registered panel is shown at startup.
        assert_eq!(state(cx), (Some("explorer".into()), true));

        select("search", cx); // another panel: switch, dock stays
        assert_eq!(state(cx), (Some("search".into()), true));

        select("search", cx); // the one on screen: hide the dock
        assert_eq!(state(cx), (Some("search".into()), false));

        select("explorer", cx); // dock hidden: show it with the chosen panel
        assert_eq!(state(cx), (Some("explorer".into()), true));

        // Hidden with the key binding, a click on the same entry brings it back.
        cx.simulate_keystrokes("cmd-b");
        select("explorer", cx);
        assert_eq!(state(cx), (Some("explorer".into()), true));
    }

    #[gpui::test]
    fn key_bindings_open_cycle_and_close_tabs(cx: &mut TestAppContext) {
        let (workspace, cx) = open_workspace(cx);
        let pane = workspace.read_with(cx, |workspace, _| workspace.pane.clone());
        // (number of tabs, index of the active one)
        let tabs = |cx: &mut gpui::VisualTestContext| {
            pane.read_with(cx, |pane, _| (pane.tab_count(), pane.active_index()))
        };
        assert_eq!(tabs(cx), (1, Some(0)));

        cx.simulate_keystrokes("cmd-n cmd-n");
        assert_eq!(tabs(cx), (3, Some(2)));

        cx.simulate_keystrokes("ctrl-tab");
        assert_eq!(tabs(cx), (3, Some(0)));
        cx.simulate_keystrokes("ctrl-shift-tab");
        assert_eq!(tabs(cx), (3, Some(2)));

        cx.simulate_keystrokes("cmd-w cmd-w cmd-w");
        assert_eq!(tabs(cx), (0, None));
        // Closing with nothing open is harmless.
        cx.simulate_keystrokes("cmd-w");
        assert_eq!(tabs(cx), (0, None));
    }

    /// Goes through the real path: keystroke -> keymap -> action -> handler on the workspace.
    #[gpui::test]
    fn key_bindings_toggle_the_docks(cx: &mut TestAppContext) {
        let (workspace, cx) = open_workspace(cx);
        let visible = |workspace: &Workspace| {
            (
                workspace.side_dock.is_visible(),
                workspace.bottom_dock.is_visible(),
            )
        };

        cx.simulate_keystrokes("cmd-b");
        workspace.read_with(cx, |workspace, _| {
            assert_eq!(visible(workspace), (false, true))
        });

        cx.simulate_keystrokes("cmd-j");
        workspace.read_with(cx, |workspace, _| {
            assert_eq!(visible(workspace), (false, false))
        });

        cx.simulate_keystrokes("cmd-b cmd-j");
        workspace.read_with(cx, |workspace, _| {
            assert_eq!(visible(workspace), (true, true))
        });
    }
}
