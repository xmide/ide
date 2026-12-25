//! The bottom dock: under the editor area, a container of panels (output, terminal, test
//! results, what plugins add), each behind a tab. Its panels come from
//! [`BottomPanelRegistry`](crate::BottomPanelRegistry); while there is none it is an empty
//! region.
//!
//! Each panel has a command in the palette, "Show <title> Panel", that shows the dock with
//! it and gives it the keyboard. A right-click on the tab strip opens a menu to take a panel
//! out of the strip or put it back; its command puts it back too. What is hidden, and the
//! panel shown, are remembered with the folder: see `session.rs`.

use gpui::{
    Action, AnyElement, App, Context, DismissEvent, Div, Global, Pixels, Point, SharedString,
    Subscription, Window, div, prelude::*,
};
use xm_actions::ActionRegistry;

use crate::{
    BottomPanelRegistry, ContextMenu, ContextMenuItem, FocusPanelView, Workspace,
    activity_bar::{PanelDock, panel_registry},
};

/// Shows the bottom dock with a panel, back in the tab strip if it was hidden, and gives it
/// the keyboard. One per panel is in the [`ActionRegistry`], under
/// `workspace.show_bottom_panel.<panel id>`.
#[derive(Clone, Debug, PartialEq, Eq, Action)]
#[action(namespace = workspace, no_json)]
pub struct ShowBottomPanel {
    pub id: SharedString,
}

/// Takes a panel out of the bottom dock's tab strip.
#[derive(Clone, Debug, PartialEq, Eq, Action)]
#[action(namespace = workspace, no_json)]
pub struct HideBottomPanel {
    pub id: SharedString,
}

const SHOW_ACTION_PREFIX: &str = "workspace.show_bottom_panel.";

/// That the app is keeping the panels' commands, with what keeps it doing so.
struct PanelCommands(#[allow(dead_code)] Subscription);

impl Global for PanelCommands {}

/// From the first call on, the [`ActionRegistry`] has a [`ShowBottomPanel`] for each panel
/// of the bottom dock, whenever they change.
pub(crate) fn keep_panel_commands(cx: &mut App) {
    if !cx.has_global::<PanelCommands>() {
        let subscription = cx.observe_global::<BottomPanelRegistry>(sync_panel_commands);
        cx.set_global(PanelCommands(subscription));
        sync_panel_commands(cx);
    }
}

fn sync_panel_commands(cx: &mut App) {
    if !cx.has_global::<ActionRegistry>() {
        return;
    }
    let panels: Vec<(SharedString, SharedString)> = panel_registry(PanelDock::Bottom, cx)
        .into_iter()
        .flat_map(|panels| panels.iter())
        .map(|panel| (panel.id.clone(), panel.title.clone()))
        .collect();
    cx.update_global::<ActionRegistry, _>(|actions, _| {
        // All again: a panel registered a second time may have another title.
        let ids = actions.iter().map(|entry| entry.id().clone());
        let old: Vec<SharedString> = ids
            .filter(|id| id.starts_with(SHOW_ACTION_PREFIX))
            .collect();
        for id in old {
            actions.unregister(&id);
        }
        for (id, title) in panels {
            let action_id = format!("{SHOW_ACTION_PREFIX}{id}");
            let title = format!("Show {title} Panel");
            // Cannot be taken: the panel ids are unique and the old ones were just removed.
            let _ = actions.register(action_id, title, ShowBottomPanel { id });
        }
    });
}

impl Workspace {
    /// The ids of the commands that show a panel this window leaves out: the registry has
    /// them for every window.
    pub(crate) fn commands_left_out(&self, cx: &App) -> Vec<SharedString> {
        let roots = self.project_roots();
        let all = panel_registry(PanelDock::Bottom, cx);
        let all = all.into_iter().flat_map(|panels| panels.iter());
        all.filter(|panel| !panel.is_for(&roots))
            .map(|panel| format!("{SHOW_ACTION_PREFIX}{}", panel.id).into())
            .collect()
    }

    /// The panel the bottom dock shows, also while the dock is hidden. `None` while it has
    /// no panel.
    pub fn active_bottom_panel(&self) -> Option<&SharedString> {
        self.active_bottom_panel.as_ref()
    }

    /// Shows a panel of the bottom dock, and the dock if it was hidden.
    pub fn select_bottom_panel(&mut self, id: &SharedString, cx: &mut Context<Self>) {
        self.active_bottom_panel = Some(id.clone());
        self.wanted_bottom_panel = None;
        self.bottom_dock.show();
        self.save_session(cx);
        cx.notify();
    }

    /// What a panel's command does: shows the dock with it, back in the tab strip if it was
    /// hidden, and gives it the keyboard. Nothing if this window has no such panel.
    pub fn show_bottom_panel(
        &mut self,
        id: &SharedString,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // In the window the dock is in, if it is out of this one.
        let again = id.clone();
        if self.in_bottom_dock_window(window, cx, move |this, window, cx| {
            this.show_bottom_panel(&again, window, cx)
        }) {
            return;
        }
        let Some(focus_view) = self.reveal_bottom_panel(id, window, cx) else {
            return;
        };
        match (
            self.dock_panel_view(PanelDock::Bottom, window, cx),
            focus_view,
        ) {
            (Some(view), Some(focus_view)) => focus_view(&view, window, cx),
            _ => self.bottom_dock_focus.focus(window),
        }
    }

    /// As [`Self::show_bottom_panel`], with `window` the one the dock is in, and the keyboard
    /// left where it is. How the panel would take it; `None` if this window has no such
    /// panel.
    pub(crate) fn reveal_bottom_panel(
        &mut self,
        id: &SharedString,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Option<FocusPanelView>> {
        let panels = self.panels_here(PanelDock::Bottom, cx);
        let panel = panels.into_iter().find(|panel| panel.id == *id)?;
        self.hidden_bottom_panels.remove(id);
        // A view built for an earlier registration of the panel is not the one to show.
        self.forget_removed_panels(cx);
        self.select_bottom_panel(id, cx);
        // Its view is built now, if this is its first time.
        self.dock_panel_view(PanelDock::Bottom, window, cx);
        Some(panel.focus_view)
    }

    /// Takes a panel out of the tab strip. If it was the one shown, the first one left takes
    /// its place; the dock stays, with nothing in it, when none is left.
    pub fn hide_bottom_panel(
        &mut self,
        id: &SharedString,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.hidden_bottom_panels.insert(id.clone());
        if self.active_bottom_panel.as_ref() == Some(id) {
            self.active_bottom_panel = None;
            self.forget_removed_panels(cx);
            // The keyboard may have been in the view that goes.
            if self.bottom_dock_focus.contains_focused(window, cx) {
                self.bottom_dock_focus.focus(window);
            }
        }
        self.save_session(cx);
        cx.notify();
    }

    pub fn is_bottom_panel_hidden(&self, id: &SharedString) -> bool {
        self.hidden_bottom_panels.contains(id)
    }

    /// Whether this window has any panel for the dock, hidden or not.
    pub(crate) fn has_bottom_panels(&self, cx: &App) -> bool {
        !self.panels_here(PanelDock::Bottom, cx).is_empty()
    }

    /// A right-click on the tab strip: a menu at `position` with a line per panel, to hide
    /// it or to show it again.
    pub(crate) fn open_bottom_dock_menu(
        &mut self,
        position: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let panels = self.panels_here(PanelDock::Bottom, cx).into_iter();
        let items = panels.map(|panel| {
            let (id, title) = (panel.id, panel.title);
            if self.hidden_bottom_panels.contains(&id) {
                ContextMenuItem::new(format!("Show {title}"), ShowBottomPanel { id })
            } else {
                ContextMenuItem::new(format!("Hide {title}"), HideBottomPanel { id })
            }
        });
        let items = items.collect();
        let focused = window.focused(cx);
        let menu = cx.new(|cx| ContextMenu::new(items, position, window, cx));
        let subscription = cx.subscribe_in(
            &menu,
            window,
            move |this, menu, _: &DismissEvent, window, cx| {
                // Not a menu opened since, by a right-click that closed this one.
                let open = this.bottom_dock_menu.as_ref();
                if open.is_some_and(|(open, _)| open == menu) {
                    this.bottom_dock_menu = None;
                    // The keyboard back where it was: the chosen action starts from there.
                    focused.as_ref().unwrap_or(&this.focus_handle).focus(window);
                    cx.notify();
                }
            },
        );
        self.bottom_dock_menu = Some((menu, subscription));
        cx.notify();
    }

    pub(crate) fn render_bottom_dock_menu(&self, cx: &App) -> Option<AnyElement> {
        let (menu, _) = self.bottom_dock_menu.as_ref()?;
        Some(ContextMenu::overlay(menu, cx))
    }

    /// The lines of the tab strip's menu, if it is open, for tests.
    #[cfg(test)]
    pub(crate) fn bottom_dock_menu_labels(&self, cx: &App) -> Option<Vec<String>> {
        let (menu, _) = self.bottom_dock_menu.as_ref()?;
        Some(menu.read(cx).labels())
    }

    /// The dock, as tall as its caller makes it: a tab per panel that is not hidden, and under them the active
    /// panel. Call only while it has a panel.
    pub(crate) fn render_bottom_dock(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let colors = xm_theme::colors(cx);
        let view = self.dock_panel_view(PanelDock::Bottom, window, cx);
        div()
            .track_focus(&self.bottom_dock_focus)
            .flex()
            .flex_col()
            .overflow_hidden()
            .bg(colors.bottom_dock_background)
            .child(self.render_dock_tabs(PanelDock::Bottom, cx))
            .child(div().flex_1().min_h_0().children(view))
    }
}
