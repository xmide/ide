//! The activity bar: one entry per registered side panel, and what selecting one does.

use std::collections::HashMap;

use gpui::{
    AnyView, App, Context, Div, MouseButton, MouseDownEvent, Pixels, SharedString, Window, div,
    prelude::*, px,
};

use xm_icons::icon;

use crate::owner_icons::render_owner_icon;
use crate::{
    BottomPanelRegistry, PanelIcon, SecondarySidePanelRegistry, SidePanel, SidePanelRegistry,
    Workspace,
};

/// The side of an icon in the activity bar.
const ICON_SIZE: Pixels = px(22.0);
const DOCK_TABS_HEIGHT: Pixels = px(28.0);

/// The docks that show registered panels.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PanelDock {
    Side,
    Secondary,
    Bottom,
}

/// The registry of a dock's panels.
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

    /// The active panel of a dock and the views built for its panels.
    fn dock_panels(&mut self, dock: PanelDock) -> (&mut Option<SharedString>, &mut PanelViews) {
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
    /// is gone, or it has none yet, the first one registered becomes active: in the bottom
    /// dock, the first one that is not hidden, and before that the one it showed the last
    /// time in this folder, once it is registered. Called before drawing.
    pub(crate) fn forget_removed_panels(&mut self, cx: &mut Context<Self>) {
        let hidden = std::mem::take(&mut self.hidden_bottom_panels);
        let mut wanted = self.wanted_bottom_panel.take();
        for dock in [PanelDock::Side, PanelDock::Secondary, PanelDock::Bottom] {
            let registry = panel_registry(dock, cx);
            let find = |id: &SharedString| registry.and_then(|registry| registry.get(id));
            let (active, views) = self.dock_panels(dock);
            views.retain(|id, (registration, _)| {
                find(id).map(|panel| panel.registration) == Some(*registration)
            });
            let arrived = |id: &SharedString| find(id).is_some() && !hidden.contains(id);
            if dock == PanelDock::Bottom && wanted.as_ref().is_some_and(arrived) {
                *active = wanted.take();
            }
            if active.as_ref().is_none_or(|id| find(id).is_none()) {
                let shown =
                    |panel: &&SidePanel| dock != PanelDock::Bottom || !hidden.contains(&panel.id);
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
        let (active, background) = match dock {
            PanelDock::Bottom => (&self.active_bottom_panel, colors.bottom_dock_background),
            PanelDock::Secondary => (&self.active_secondary_panel, colors.bottom_dock_background),
            PanelDock::Side => (&self.active_panel, colors.side_dock_background),
        };
        let registry = panel_registry(dock, cx);
        let panels: Vec<SidePanel> = registry
            .into_iter()
            .flat_map(|all| all.iter().cloned())
            .filter(|panel| dock != PanelDock::Bottom || !self.is_bottom_panel_hidden(&panel.id))
            .collect();
        let tabs = panels.into_iter().map(|panel| {
            let is_active = active.as_ref() == Some(&panel.id);
            let selector = format!("dock-tab-{}", panel.id);
            div()
                .debug_selector(|| selector)
                .h_full()
                .px(px(10.0))
                .flex()
                .items_center()
                .cursor_pointer()
                .border_b_2()
                .border_color(if is_active { colors.accent } else { background })
                .when(!is_active, |this| {
                    this.text_color(colors.text_muted)
                        .hover(|style| style.text_color(colors.text))
                })
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _: &MouseDownEvent, _window, cx| match dock {
                        PanelDock::Side => this.select_panel(&panel.id, cx),
                        PanelDock::Secondary => this.select_secondary_panel(&panel.id, cx),
                        PanelDock::Bottom => this.select_bottom_panel(&panel.id, cx),
                    }),
                )
                .child(panel.title)
        });
        div()
            .h(DOCK_TABS_HEIGHT)
            .flex_none()
            .flex()
            .flex_row()
            .overflow_hidden()
            .border_b_1()
            .border_color(colors.border)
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
            .children(tabs)
    }

    /// The view built for a panel in this window, if it has been shown.
    pub(crate) fn panel_view(&self, id: &str) -> Option<&AnyView> {
        self.panel_views.get(id).map(|(_, view)| view)
    }

    /// One square per registered panel, top to bottom.
    pub(crate) fn render_activity_bar(&self, cx: &mut Context<Self>) -> Div {
        let colors = xm_theme::colors(cx);
        let width = xm_theme::sizes(cx).activity_bar_width;
        let text = |is_active| match is_active {
            true => colors.frame_text,
            false => colors.frame_text_muted,
        };
        let panels: Vec<SidePanel> = cx
            .try_global::<SidePanelRegistry>()
            .map(|registry| registry.iter().cloned().collect())
            .unwrap_or_default();

        let entries = panels.into_iter().map(|panel| {
            // An entry looks active only while its panel is actually on screen.
            let selector = format!("activity-bar-icon-{}", panel.id);
            let is_active =
                self.side_dock.is_visible() && self.active_panel.as_ref() == Some(&panel.id);
            div()
                .size(width)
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
                // The icon lights up with the pointer anywhere on the entry.
                .group("activity-bar-entry")
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _: &MouseDownEvent, _window, cx| {
                        this.select_panel(&panel.id, cx)
                    }),
                )
                .child(
                    div().debug_selector(|| selector).child(match panel.icon {
                        PanelIcon::Drawing(drawing) => icon(drawing, ICON_SIZE, text(is_active))
                            .group_hover("activity-bar-entry", |style| {
                                style.text_color(colors.frame_text)
                            })
                            .into_any_element(),
                        PanelIcon::Owner { id, name } => {
                            render_owner_icon(&id, &name, ICON_SIZE, text(is_active), cx)
                                .into_any_element()
                        }
                    }),
                )
        });

        div()
            .w(width)
            .flex_none()
            .flex()
            .flex_col()
            .overflow_hidden()
            .bg(colors.activity_bar_background)
            .children(entries)
    }
}
