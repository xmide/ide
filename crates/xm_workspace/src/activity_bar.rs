//! The activity bar: one entry per registered side panel, and what selecting one does.

use gpui::{
    AnyView, Context, Div, MouseButton, MouseDownEvent, SharedString, Window, div, prelude::*,
};

use crate::{ACTIVITY_BAR_WIDTH, SidePanel, SidePanelRegistry, Workspace};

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

    /// Drops the views built for panels that have been removed from the registry, or
    /// removed and registered again, since they were built. If the active panel is gone, the
    /// first one takes its place. Called before drawing.
    pub(crate) fn forget_removed_panels(&mut self, cx: &mut Context<Self>) {
        let registry = cx.try_global::<SidePanelRegistry>();
        let find = |id: &SharedString| registry.and_then(|registry| registry.get(id));
        self.panel_views.retain(|id, (registration, _)| {
            find(id).map(|panel| panel.registration) == Some(*registration)
        });
        if self
            .active_panel
            .as_ref()
            .is_some_and(|id| find(id).is_none())
        {
            let first = registry.and_then(|registry| registry.iter().next());
            self.active_panel = first.map(|panel| panel.id.clone());
        }
    }

    /// The view of the active panel, built the first time it is asked for. `None` when no
    /// panel is active.
    pub(crate) fn active_panel_view(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyView> {
        let id = self.active_panel.clone()?;
        if let Some((_, view)) = self.panel_views.get(&id) {
            return Some(view.clone());
        }
        let panel = cx.try_global::<SidePanelRegistry>()?.get(&id)?;
        let (build_view, registration) = (panel.build_view.clone(), panel.registration);
        let view = build_view(cx.weak_entity(), window, cx);
        self.panel_views.insert(id, (registration, view.clone()));
        Some(view)
    }

    /// The view built for a panel in this window, if it has been shown.
    pub(crate) fn panel_view(&self, id: &str) -> Option<&AnyView> {
        self.panel_views.get(id).map(|(_, view)| view)
    }

    /// One square per registered panel, top to bottom.
    pub(crate) fn render_activity_bar(&self, cx: &mut Context<Self>) -> Div {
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
}
