//! The secondary side dock: on the right of the editor area, for panels that sit beside the
//! code rather than replace the Explorer (a chat, an outline). Its panels come from
//! [`SecondarySidePanelRegistry`](crate::SecondarySidePanelRegistry). Nothing built in adds
//! one, so the dock is not drawn until something does; then it shows the first panel.

use gpui::{Context, Div, Pixels, SharedString, Window, div, prelude::*};

use crate::{
    Workspace,
    activity_bar::{PanelDock, panel_registry},
};

impl Workspace {
    /// The panel the secondary side dock shows. `None` while it has no panel.
    pub fn active_secondary_panel(&self) -> Option<&SharedString> {
        self.active_secondary_panel.as_ref()
    }

    /// Whether the secondary side dock is on screen: it has a panel and is not hidden.
    pub fn is_secondary_dock_shown(&self) -> bool {
        self.active_secondary_panel.is_some() && self.secondary_dock.is_visible()
    }

    /// Hides the secondary side dock, or shows it again at the size it had. Without a panel
    /// there is nothing to show either way.
    pub fn toggle_secondary_side_dock(&mut self, cx: &mut Context<Self>) {
        self.secondary_dock.toggle();
        cx.notify();
    }

    /// Shows a panel of the secondary side dock, and the dock if it was hidden.
    pub fn select_secondary_panel(&mut self, id: &SharedString, cx: &mut Context<Self>) {
        self.active_secondary_panel = Some(id.clone());
        self.secondary_dock.show();
        cx.notify();
    }

    /// The dock, `width` wide: its active panel, under a row to switch panels when it has
    /// several. Call only while it has a panel.
    pub(crate) fn render_secondary_dock(
        &mut self,
        width: Pixels,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let colors = xm_theme::colors(cx);
        let view = self.dock_panel_view(PanelDock::Secondary, window, cx);
        // Tabs to choose a panel only when there is more than one.
        let several = panel_registry(PanelDock::Secondary, cx).is_some_and(|all| all.len() > 1);
        let tabs = several.then(|| self.render_dock_tabs(PanelDock::Secondary, cx));
        div()
            .track_focus(&self.secondary_dock_focus)
            .w(width)
            .flex_none()
            .flex()
            .flex_col()
            .overflow_hidden()
            .bg(colors.bottom_dock_background)
            .children(tabs)
            .child(div().flex_1().min_h_0().children(view))
    }
}
