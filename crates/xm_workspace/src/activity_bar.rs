//! The panels of each dock: which one is active, the views built for them, and the tabs that
//! choose one. Those of the side dock are chosen in the rail: see `rail.rs`.

use std::collections::HashMap;

use gpui::{
    AnyView, App, Context, Div, MouseButton, MouseDownEvent, SharedString, Window, prelude::*, px,
};

use crate::rail::render_badge;
use crate::tabs::{DOCK_TABS_HEIGHT, EDITOR_TABS_HEIGHT, TabState, tab, tab_row, tab_strip};
use crate::{
    AgentsPanel, BottomPanelRegistry, ProblemsPanel, SecondarySidePanelRegistry, SidePanel,
    SidePanelRegistry, SourceControlPanel, Workspace,
};

/// The docks that show registered panels.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PanelDock {
    Side,
    Secondary,
    Bottom,
}

/// The registry of a dock's panels, also those this or that window leaves out: see
/// [`Workspace::panels_here`].
pub(crate) fn panel_registry(dock: PanelDock, cx: &App) -> Option<&SidePanelRegistry> {
    match dock {
        PanelDock::Side => cx.try_global::<SidePanelRegistry>(),
        PanelDock::Secondary => Some(cx.try_global::<SecondarySidePanelRegistry>()?),
        PanelDock::Bottom => Some(cx.try_global::<BottomPanelRegistry>()?),
    }
}

/// The views built for a dock's panels, by panel id, each with its registration.
type PanelViews = HashMap<SharedString, (u64, AnyView)>;

impl Workspace {
    /// The panels of a dock that this window shows, in registration order: those that are
    /// for any folder or for a kind of project this one has.
    pub(crate) fn panels_here(&self, dock: PanelDock, cx: &App) -> Vec<SidePanel> {
        let roots = self.project_roots();
        let panels = panel_registry(dock, cx)
            .into_iter()
            .flat_map(|all| all.iter());
        panels
            .filter(|panel| panel.is_for(&roots))
            .cloned()
            .collect()
    }

    /// The active panel of each dock: side, secondary and bottom.
    pub(crate) fn active_panels(&self) -> [Option<SharedString>; 3] {
        [
            self.active_panel.clone(),
            self.active_secondary_panel.clone(),
            self.active_bottom_panel.clone(),
        ]
    }

    pub fn active_panel(&self) -> Option<&SharedString> {
        self.active_panel.as_ref()
    }

    /// Whether the side dock is there and shows this panel.
    pub(crate) fn is_panel_on_screen(&self, id: &SharedString) -> bool {
        self.side_dock.is_visible() && self.active_panel.as_ref() == Some(id)
    }

    /// What a click on an entry of the rail does: show that panel, or, if it is already the
    /// one on screen, hide the side dock.
    pub fn select_panel(&mut self, id: &SharedString, cx: &mut Context<Self>) {
        // Out of the main window: the panel is shown in the dock's own.
        if self.front_dock_window(PanelDock::Side, cx) {
            self.active_panel = Some(id.clone());
        } else if self.is_panel_on_screen(id) {
            self.side_dock.toggle();
        } else {
            self.active_panel = Some(id.clone());
            self.side_dock.show();
        }
        cx.notify();
    }

    /// Shows a panel of the side dock, and the dock if it was hidden, for something that
    /// happened: nothing if this window has no such panel. A dock that is out in a window
    /// of its own is not brought to the front.
    pub(crate) fn reveal_side_panel(&mut self, id: &SharedString, cx: &mut Context<Self>) {
        let panels = self.panels_here(PanelDock::Side, cx);
        if !panels.iter().any(|panel| panel.id == *id) {
            return;
        }
        self.active_panel = Some(id.clone());
        if !self.is_dock_out(PanelDock::Side) {
            self.side_dock.show();
        }
        cx.notify();
    }

    /// The active panel of a dock and the views built for its panels.
    pub(crate) fn dock_panels(
        &mut self,
        dock: PanelDock,
    ) -> (&mut Option<SharedString>, &mut PanelViews) {
        match dock {
            PanelDock::Side => (&mut self.active_panel, &mut self.panel_views),
            PanelDock::Secondary => (
                &mut self.active_secondary_panel,
                &mut self.secondary_panel_views,
            ),
            PanelDock::Bottom => (&mut self.active_bottom_panel, &mut self.bottom_panel_views),
        }
    }

    /// For each dock: drops the views built for panels that have been removed from its
    /// registry, or removed and registered again, since they were built. If its active panel
    /// is gone, or is not for the projects there are now, or it has none yet, the first one
    /// that this window shows becomes active: in the bottom
    /// dock, the first one that is not hidden, and before that the one it showed the last
    /// time in this folder, once it is registered. Called before drawing.
    pub(crate) fn forget_removed_panels(&mut self, cx: &mut Context<Self>) {
        let hidden = std::mem::take(&mut self.hidden_bottom_panels);
        let mut wanted = self.wanted_bottom_panel.take();
        let roots = self.project_roots();
        for dock in [PanelDock::Side, PanelDock::Secondary, PanelDock::Bottom] {
            let registry = panel_registry(dock, cx);
            let find = |id: &SharedString| registry.and_then(|registry| registry.get(id));
            let is_here = |id: &SharedString| find(id).is_some_and(|panel| panel.is_for(&roots));
            let (active, views) = self.dock_panels(dock);
            // A view whose projects went is kept: they may come back.
            views.retain(|id, (registration, _)| {
                find(id).map(|panel| panel.registration) == Some(*registration)
            });
            let arrived = |id: &SharedString| is_here(id) && !hidden.contains(id);
            if dock == PanelDock::Bottom && wanted.as_ref().is_some_and(arrived) {
                *active = wanted.take();
            }
            if active.as_ref().is_none_or(|id| !is_here(id)) {
                let shown = |panel: &&SidePanel| {
                    let is_hidden = dock == PanelDock::Bottom && hidden.contains(&panel.id);
                    panel.is_for(&roots) && !is_hidden
                };
                let first = registry.and_then(|registry| registry.iter().find(shown));
                *active = first.map(|panel| panel.id.clone());
            }
        }
        self.hidden_bottom_panels = hidden;
        self.wanted_bottom_panel = wanted;
    }

    /// The view of the active panel of the side dock, built the first time it is asked for.
    /// `None` when no panel is active.
    pub(crate) fn active_panel_view(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyView> {
        self.dock_panel_view(PanelDock::Side, window, cx)
    }

    /// The view of the active panel of a dock, built the first time it is asked for.
    pub(crate) fn dock_panel_view(
        &mut self,
        dock: PanelDock,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyView> {
        let (active, views) = self.dock_panels(dock);
        let id = active.clone()?;
        if let Some((_, view)) = views.get(&id) {
            return Some(view.clone());
        }
        let panel = panel_registry(dock, cx)?.get(&id)?;
        let (build_view, registration) = (panel.build_view.clone(), panel.registration);
        let view = build_view(cx.weak_entity(), window, cx);
        let (_, views) = self.dock_panels(dock);
        views.insert(id, (registration, view.clone()));
        Some(view)
    }

    /// One tab per panel of a dock, by title, the active one marked. A click shows that
    /// panel. The bottom dock's has no tab for a hidden panel, and a menu on a right-click.
    pub(crate) fn render_dock_tabs(&self, dock: PanelDock, cx: &mut Context<Self>) -> Div {
        let colors = xm_theme::colors(cx);
        let active = match dock {
            PanelDock::Bottom => &self.active_bottom_panel,
            PanelDock::Secondary => &self.active_secondary_panel,
            PanelDock::Side => &self.active_panel,
        };
        let mut panels = self.panels_here(dock, cx);
        if dock == PanelDock::Bottom {
            panels.retain(|panel| !self.is_bottom_panel_hidden(&panel.id));
        }
        // The tab that became active since they were last drawn is brought into view.
        let (id, place) = match dock {
            PanelDock::Side => ("side-dock-tab-row", 0),
            PanelDock::Secondary => ("secondary-dock-tab-row", 1),
            PanelDock::Bottom => ("bottom-dock-tab-row", 2),
        };
        let (scroll, shown) = &self.dock_tab_scrolls[place];
        if *shown.borrow() != *active {
            shown.replace(active.clone());
            let at = panels
                .iter()
                .position(|panel| Some(&panel.id) == active.as_ref());
            if let Some(at) = at {
                scroll.scroll_to_item(at);
            }
        }
        let tabs = panels.into_iter().map(|panel| {
            let state = match active.as_ref() == Some(&panel.id) {
                true => TabState::Active,
                false => TabState::Inactive,
            };
            let selector = format!("dock-tab-{}", panel.id);
            let count = self.panel_badge(&panel.id, panel.badge, cx);
            let badge = count.map(|count| {
                let selector = format!("dock-tab-badge-{}", panel.id);
                render_badge(count, &colors).debug_selector(|| selector)
            });
            tab(selector, state, &colors)
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _: &MouseDownEvent, window, cx| match dock {
                        PanelDock::Side => this.select_panel(&panel.id, cx),
                        PanelDock::Secondary => {
                            if panel.id == AgentsPanel::ID {
                                // The count on it is of all chats. A subagent that is read
                                // stays, and the panel says there that the chat asks.
                                let is_seen = this.is_secondary_dock_shown()
                                    && this.active_secondary_panel() == Some(&panel.id);
                                this.turn_to_asking_chat(is_seen, window, cx);
                            }
                            this.select_secondary_panel(&panel.id, cx);
                        }
                        PanelDock::Bottom => this.select_bottom_panel(&panel.id, cx),
                    }),
                )
                .child(panel.title)
                .children(badge)
        });
        let height = match dock {
            PanelDock::Bottom => DOCK_TABS_HEIGHT,
            // Beside the tabs of the panes: the lines under them are one.
            PanelDock::Secondary | PanelDock::Side => EDITOR_TABS_HEIGHT,
        };
        tab_strip(height, &colors)
            .text_size(px(12.5))
            .when(dock == PanelDock::Bottom, |strip| {
                strip
                    .debug_selector(|| "bottom-dock-tabs".into())
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(|this, event: &MouseDownEvent, window, cx| {
                            this.open_bottom_dock_menu(event.position, window, cx);
                            // The menu has the keyboard: the press does not give it to the
                            // dock.
                            cx.stop_propagation();
                        }),
                    )
            })
            .child(tab_row(id, px(16.0), scroll).children(tabs))
            // Beside the tabs, which scroll: always there.
            .when(dock != PanelDock::Side, |strip| {
                let button = self.render_dock_window_button(dock, cx);
                strip.child(button.flex_none().ml_auto())
            })
    }

    /// The count that this window shows on a panel: `of_all`, the registry's, which is of
    /// every window, but for a panel of which each has its own.
    pub(crate) fn panel_badge(&self, id: &str, of_all: Option<usize>, cx: &App) -> Option<usize> {
        let count = match id {
            ProblemsPanel::ID => {
                let (errors, warnings) = self.problem_counts();
                errors + warnings
            }
            SourceControlPanel::ID => self.change_count(cx),
            AgentsPanel::ID => self.agent_questions(cx),
            _ => return of_all,
        };
        Some(count).filter(|count| *count > 0)
    }

    /// The view built for a panel in this window, if it has been shown.
    pub(crate) fn panel_view(&self, id: &str) -> Option<&AnyView> {
        self.panel_views.get(id).map(|(_, view)| view)
    }
}
