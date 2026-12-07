//! The bottom dock: under the editor area, a container of panels (output, terminal, test
//! results, what plugins add), each behind a tab. Its panels come from
//! [`BottomPanelRegistry`](crate::BottomPanelRegistry); while there is none it is an empty
//! region.

use gpui::{Context, Div, Pixels, SharedString, Window, div, prelude::*};

use crate::{Workspace, activity_bar::PanelDock};

impl Workspace {
    /// The panel the bottom dock shows, also while the dock is hidden. `None` while it has
    /// no panel.
    pub fn active_bottom_panel(&self) -> Option<&SharedString> {
        self.active_bottom_panel.as_ref()
    }

    /// Shows a panel of the bottom dock, and the dock if it was hidden.
    pub fn select_bottom_panel(&mut self, id: &SharedString, cx: &mut Context<Self>) {
        self.active_bottom_panel = Some(id.clone());
        self.bottom_dock.show();
        cx.notify();
    }

    /// The dock, `height` tall: a tab per panel, and under them the active panel. Call only
    /// while it has a panel.
    pub(crate) fn render_bottom_dock(
        &mut self,
        height: Pixels,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let colors = xm_theme::colors(cx);
        let view = self.dock_panel_view(PanelDock::Bottom, window, cx);
        div()
            .h(height)
            .flex_none()
            .flex()
            .flex_col()
            .overflow_hidden()
            .bg(colors.bottom_dock_background)
            .child(self.render_dock_tabs(PanelDock::Bottom, cx))
            .child(div().flex_1().min_h_0().children(view))
    }
}
